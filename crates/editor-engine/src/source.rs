use editor_gpu::interop::{FrameLease, Importer};
use editor_media::decode::{
    Backend, DecodedFrame, ForwardStep, MemoryFrame, SeekOutcome, SoftwareDecoder, VideoDecoder,
};
use std::path::{Path, PathBuf};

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
    match open_at_with_surface_cap_cancelable(
        backend,
        path,
        policy,
        seconds,
        max_held_surfaces,
        &|| false,
    )? {
        Some(pair) => Ok(pair),
        None => Err("cancelled while opening video decoder".into()),
    }
}

pub fn open_at_with_surface_cap_cancelable(
    backend: Backend,
    path: &Path,
    policy: Policy,
    seconds: f64,
    max_held_surfaces: usize,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<(Forward, Option<Frame>)>, String> {
    if is_cancelled() {
        return Ok(None);
    }
    let open_software = |refusal: String| -> Result<Option<(Forward, Option<Frame>)>, String> {
        if is_cancelled() {
            return Ok(None);
        }
        let mut decoder = SoftwareDecoder::open(path).map_err(|e| {
            format!("{refusal}; the software decoder could not open it either: {e}")
        })?;
        let (shown, ahead) = match decoder
            .sample_and_ahead_cancelable(seconds, is_cancelled)
            .map_err(|e| format!("{refusal}; the software decoder failed to seek: {e}"))?
        {
            SeekOutcome::Found { shown, ahead } => (shown, ahead),
            SeekOutcome::Cancelled => return Ok(None),
        };
        let shown = shown.map(Frame::Memory);
        let ahead = ahead.map(Frame::Memory);
        let shown_pts = shown
            .as_ref()
            .map(|f| f.info().pts as f64 * f.info().time_base.as_f64());
        let had_shown = shown.is_some();
        let mut forward = Forward::from_seek(
            Decoder::Software { decoder, refusal },
            seconds,
            had_shown,
            ahead,
        )
        .with_source(path, policy);
        forward.last_pts = shown_pts;
        Ok(Some((forward, shown)))
    };
    if policy == Policy::SoftwareOnly {
        return open_software("the software decoder was asked for".into());
    }
    let hw =
        VideoDecoder::open_with_surface_cap(path, backend, max_held_surfaces).and_then(|mut d| {
            match d.sample_and_ahead_cancelable(seconds, is_cancelled)? {
                SeekOutcome::Found { shown, ahead } => Ok(Some((d, shown, ahead))),
                SeekOutcome::Cancelled => Ok(None),
            }
        });
    match hw {
        Ok(None) => Ok(None),
        Ok(Some((d, shown, ahead))) => {
            let shown = shown.map(Frame::Hardware);
            let ahead = ahead.map(Frame::Hardware);
            let shown_pts = shown
                .as_ref()
                .map(|f| f.info().pts as f64 * f.info().time_base.as_f64());
            let had_shown = shown.is_some();
            let mut forward = Forward::from_seek(Decoder::Hardware(d), seconds, had_shown, ahead)
                .with_source(path, policy);
            forward.last_pts = shown_pts;
            Ok(Some((forward, shown)))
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

    pub fn dimensions(&self) -> (u32, u32) {
        let info = match self {
            Decoder::Hardware(d) => d.info(),
            Decoder::Software { decoder, .. } => decoder.info(),
        };
        (info.width, info.height)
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

    pub fn keyframe_seconds_at_or_before(&self, seconds: f64) -> Option<f64> {
        match self {
            Decoder::Hardware(d) => d.keyframe_seconds_at_or_before(seconds),
            Decoder::Software { decoder, .. } => decoder.keyframe_seconds_at_or_before(seconds),
        }
    }

    pub fn sample_and_ahead_cancelable(
        &mut self,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<SeekOutcome<Frame>, String> {
        match self {
            Decoder::Hardware(d) => match d
                .sample_and_ahead_cancelable(seconds, is_cancelled)
                .map_err(|e| e.to_string())?
            {
                SeekOutcome::Found { shown, ahead } => Ok(SeekOutcome::Found {
                    shown: shown.map(Frame::Hardware),
                    ahead: ahead.map(Frame::Hardware),
                }),
                SeekOutcome::Cancelled => Ok(SeekOutcome::Cancelled),
            },
            Decoder::Software { decoder, .. } => match decoder
                .sample_and_ahead_cancelable(seconds, is_cancelled)
                .map_err(|e| e.to_string())?
            {
                SeekOutcome::Found { shown, ahead } => Ok(SeekOutcome::Found {
                    shown: shown.map(Frame::Memory),
                    ahead: ahead.map(Frame::Memory),
                }),
                SeekOutcome::Cancelled => Ok(SeekOutcome::Cancelled),
            },
        }
    }

    pub fn advance_forward_cancelable(
        &mut self,
        target_seconds: f64,
        skip_unreferenced: bool,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<ForwardStep<Frame>, String> {
        match self {
            Decoder::Hardware(d) => match d
                .advance_forward_cancelable(target_seconds, skip_unreferenced, is_cancelled)
                .map_err(|e| e.to_string())?
            {
                ForwardStep::Reached { newest, ahead } => Ok(ForwardStep::Reached {
                    newest: newest.map(Frame::Hardware),
                    ahead: ahead.map(Frame::Hardware),
                }),
                ForwardStep::Cancelled => Ok(ForwardStep::Cancelled),
            },
            Decoder::Software { decoder, .. } => match decoder
                .advance_forward_cancelable(target_seconds, skip_unreferenced, is_cancelled)
                .map_err(|e| e.to_string())?
            {
                ForwardStep::Reached { newest, ahead } => Ok(ForwardStep::Reached {
                    newest: newest.map(Frame::Memory),
                    ahead: ahead.map(Frame::Memory),
                }),
                ForwardStep::Cancelled => Ok(ForwardStep::Cancelled),
            },
        }
    }

    pub fn decode_gop_through(
        &mut self,
        seconds: f64,
        mut on_frame: impl FnMut(Frame) -> Result<(), String>,
    ) -> Result<(Option<Frame>, bool), String> {
        match self {
            Decoder::Hardware(d) => d
                .decode_gop_through_and_ahead(seconds, |f| on_frame(Frame::Hardware(f)))
                .map(|(ahead, eof)| (ahead.map(Frame::Hardware), eof))
                .map_err(|e| e.to_string()),
            Decoder::Software { decoder, .. } => decoder
                .decode_gop_through_and_ahead(seconds, |f| on_frame(Frame::Memory(f)))
                .map(|(ahead, eof)| (ahead.map(Frame::Memory), eof))
                .map_err(|e| e.to_string()),
        }
    }
}

pub const FORWARD_REACH: f64 = 2.0;
const BACKWARD_GOP_REACH: f64 = 5.0;

pub enum Advance {
    New(Frame),
    Same,
    Nothing,
    Cancelled,
}

pub struct Forward {
    decoder: Decoder,
    asked: Option<f64>,
    last_pts: Option<f64>,
    ahead: Option<Frame>,
    seeks: usize,
    path: Option<PathBuf>,
    policy: Policy,
}

impl Forward {
    pub fn new(decoder: Decoder) -> Self {
        Self {
            decoder,
            asked: None,
            last_pts: None,
            ahead: None,
            seeks: 0,
            path: None,
            policy: Policy::Fallback,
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
            last_pts: had_shown.then_some(seconds),
            ahead,
            seeks: 1,
            path: None,
            policy: Policy::Fallback,
        }
    }

    pub fn with_source(mut self, path: &Path, policy: Policy) -> Self {
        self.path = Some(path.to_path_buf());
        self.policy = policy;
        self
    }

    pub fn decoder(&self) -> &Decoder {
        &self.decoder
    }

    pub fn seeks(&self) -> usize {
        self.seeks
    }

    pub fn asked(&self) -> Option<f64> {
        self.asked
    }

    pub fn is_forward_reachable(&self, seconds: f64) -> bool {
        let Some(asked) = self
            .asked
            .filter(|&a| seconds >= a && seconds - a <= FORWARD_REACH)
        else {
            return false;
        };
        let current_pos = self
            .ahead_pts_seconds()
            .or(self.last_pts)
            .unwrap_or(asked)
            .max(asked);
        let frame_dur = self.decoder.frame_duration().unwrap_or(1.0 / 30.0);
        let keyframe_margin = (4.0 * frame_dur).max(0.15);
        !(seconds - current_pos > keyframe_margin
            && self
                .decoder
                .keyframe_seconds_at_or_before(seconds)
                .is_some_and(|kf| kf > current_pos + keyframe_margin))
    }

    pub fn is_backward_step(&self, seconds: f64) -> bool {
        self.asked
            .is_some_and(|a| seconds + 1e-4 < a && a - seconds <= BACKWARD_GOP_REACH)
    }

    fn fallback_to_software(&mut self, hw_err: &str) -> Result<(), String> {
        if self.policy != Policy::Fallback || !matches!(self.decoder, Decoder::Hardware(_)) {
            return Err(hw_err.to_string());
        }
        let Some(path) = self.path.as_deref() else {
            return Err(hw_err.to_string());
        };
        let refusal = format!("hardware decode failed ({hw_err})");
        let decoder = SoftwareDecoder::open(path).map_err(|e| {
            format!("{refusal}; the software decoder could not open it either: {e}")
        })?;
        self.decoder = Decoder::Software { decoder, refusal };
        self.forget();
        Ok(())
    }

    /// Decodes the entire GOP `[keyframe ..= seconds]` sequentially, emitting each frame as
    /// `Some(frame)` (or `None` before retrying in software after a hardware decode error).
    pub fn decode_gop_through(
        &mut self,
        seconds: f64,
        mut on_event: impl FnMut(Option<Frame>) -> Result<(), String>,
    ) -> Result<(Option<f64>, bool), String> {
        self.forget();
        let mut last_pts = None;
        let tb = self.decoder.time_base().as_f64();
        let attempt = self.decoder.decode_gop_through(seconds, |f| {
            last_pts = Some(f.info().pts as f64 * tb);
            on_event(Some(f))
        });
        let (ahead, eof) = match attempt {
            Ok(done) => Ok(done),
            Err(hw_err) => {
                self.fallback_to_software(&hw_err)?;
                on_event(None)?;
                last_pts = None;
                let tb = self.decoder.time_base().as_f64();
                self.decoder.decode_gop_through(seconds, |f| {
                    last_pts = Some(f.info().pts as f64 * tb);
                    on_event(Some(f))
                })
            }
        }?;
        let tb = self.decoder.time_base().as_f64();
        let next_pts = ahead.as_ref().map(|f| f.info().pts as f64 * tb);
        self.seeks += 1;
        self.last_pts = last_pts;
        self.ahead = ahead;
        self.asked = last_pts.map(|_| seconds);
        Ok((next_pts, eof))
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
        self.last_pts = None;
        self.ahead = None;
    }

    pub fn advance(&mut self, seconds: f64) -> Result<Advance, String> {
        self.advance_cancelable(seconds, &|| false)
    }

    pub fn advance_cancelable(
        &mut self,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Advance, String> {
        if is_cancelled() {
            return Ok(Advance::Cancelled);
        }
        let target = seconds + 1e-4;
        let tb = self.decoder.time_base().as_f64();
        let at = |f: &Frame| f.info().pts as f64 * tb;
        if let Some(asked) = self
            .asked
            .filter(|&a| seconds >= a && seconds - a <= FORWARD_REACH)
        {
            if self.ahead.as_ref().is_some_and(|f| at(f) > target) {
                self.asked = Some(seconds);
                return Ok(Advance::Same);
            }
            let current_pos = self
                .ahead_pts_seconds()
                .or(self.last_pts)
                .unwrap_or(asked)
                .max(asked);
            let frame_dur = self.decoder.frame_duration().unwrap_or(1.0 / 30.0);
            let keyframe_margin = (4.0 * frame_dur).max(0.15);
            let newer_keyframe = seconds - current_pos > keyframe_margin
                && self
                    .decoder
                    .keyframe_seconds_at_or_before(seconds)
                    .is_some_and(|kf| kf > current_pos + keyframe_margin);
            if !newer_keyframe {
                let mut newest = self.ahead.take();
                if let Some(f) = &newest {
                    self.last_pts = Some(at(f));
                }
                let skip_unreferenced = seconds - current_pos > 2.0 * frame_dur;
                match self.decoder.advance_forward_cancelable(
                    target,
                    skip_unreferenced,
                    is_cancelled,
                ) {
                    Ok(ForwardStep::Cancelled) => {
                        self.forget();
                        return Ok(Advance::Cancelled);
                    }
                    Ok(ForwardStep::Reached {
                        newest: decoded_newest,
                        ahead,
                    }) => {
                        if let Some(f) = decoded_newest {
                            self.last_pts = Some(at(&f));
                            newest = Some(f);
                        }
                        self.ahead = ahead;
                        self.asked = Some(seconds);
                        return Ok(newest.map_or(Advance::Same, Advance::New));
                    }
                    Err(hw_err) => {
                        self.fallback_to_software(&hw_err)?;
                    }
                }
            }
        }
        if is_cancelled() {
            return Ok(Advance::Cancelled);
        }
        let outcome = match self
            .decoder
            .sample_and_ahead_cancelable(seconds, is_cancelled)
        {
            Ok(outcome) => outcome,
            Err(hw_err) => {
                self.fallback_to_software(&hw_err)?;
                self.decoder
                    .sample_and_ahead_cancelable(seconds, is_cancelled)?
            }
        };
        match outcome {
            SeekOutcome::Cancelled => {
                self.forget();
                Ok(Advance::Cancelled)
            }
            SeekOutcome::Found { shown, ahead } => {
                self.seeks += 1;
                Ok(self.apply_seek(seconds, shown, ahead))
            }
        }
    }

    fn apply_seek(&mut self, seconds: f64, shown: Option<Frame>, ahead: Option<Frame>) -> Advance {
        let tb = self.decoder.time_base().as_f64();
        self.last_pts = shown.as_ref().map(|f| f.info().pts as f64 * tb);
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

    #[test]
    fn forward_jump_across_newer_keyframe_seeks_and_cancel_recovers() {
        use std::sync::atomic::AtomicBool;
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let multi_gop =
            std::env::temp_dir().join(format!("editor-engine-multigop-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&multi_gop);
        let no_cancel = AtomicBool::new(false);
        crate::proxy::generate_proxy(
            &clip,
            &multi_gop,
            &crate::proxy::ProxyOptions {
                max_width: 256,
                max_height: 144,
                bit_rate: 1_000_000,
                gop_size: 10,
            },
            &no_cancel,
            |_| {},
        )
        .expect("generate multi-GOP fixture");

        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = backend_for(&importer).expect("backend");
        let (mut fwd, shown0) =
            open_at(backend.clone(), &multi_gop, Policy::Fallback, 0.0).expect("open at 0");
        assert!(shown0.is_some());
        assert_eq!(fwd.seeks(), 1);

        // Normal +1/+2 frame playback stays linear with zero reseeks.
        assert!(matches!(
            fwd.advance(1.0 / 30.0).expect("f1"),
            Advance::New(_)
        ));
        assert!(matches!(
            fwd.advance(2.0 / 30.0).expect("f2"),
            Advance::New(_)
        ));
        assert_eq!(fwd.seeks(), 1, "playback steps must not reseek");

        // Forward jump within FORWARD_REACH (2.0s) crossing newer keyframes seeks directly.
        let jumped = fwd.advance(1.2).expect("jump to 1.2s");
        let jumped_pts = match jumped {
            Advance::New(f) => f.info().pts,
            _ => panic!("expected new frame on jump to 1.2s"),
        };
        assert_eq!(
            fwd.seeks(),
            2,
            "forward jump across newer keyframes must seek instead of decoding linearly"
        );

        let (_, cold_shown) =
            open_at(backend, &multi_gop, Policy::Fallback, 1.2).expect("cold open at 1.2s");
        assert_eq!(
            jumped_pts,
            cold_shown.expect("cold frame").info().pts,
            "keyframe-aware jump must land on the exact same PTS as a cold seek"
        );

        // Cooperative cancellation must not increment seeks and subsequent uncancelled advance recovers exact PTS.
        let cancelled = fwd
            .advance_cancelable(1.7, &|| true)
            .expect("cancelled advance");
        assert!(matches!(cancelled, Advance::Cancelled));
        assert_eq!(fwd.seeks(), 2);

        let recovered = fwd
            .advance_cancelable(1.7, &|| false)
            .expect("recovered advance");
        let rec_pts = match recovered {
            Advance::New(f) => f.info().pts as f64 * f.info().time_base.as_f64(),
            _ => panic!("expected frame after cancel recovery"),
        };
        assert!(
            (rec_pts - 1.7).abs() < 0.05,
            "recovered frame PTS {rec_pts} should match 1.7s"
        );
        let _ = std::fs::remove_file(&multi_gop);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn videotoolbox_h264_open_gop_back_seek_has_zero_silent_corruption_and_falls_back_cleanly() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let backend = backend_for(&importer).expect("backend");
        for (name, hw_must_succeed) in [
            ("testsrc2-256x144-30fps.mp4", true),
            ("testsrc2-256x144-vfr.mp4", false),
            ("testsrc2-256x144-30fps-bframes.mp4", false),
        ] {
            let clip = dir.join(name);
            let mut seq = SoftwareDecoder::open(&clip).expect("sw");
            let mut refs = Vec::new();
            while let Some(f) = seq.next_frame().expect("sw next") {
                refs.push(f);
            }
            let check_planes = |pts: i64, y: &[u8], tag: &str| {
                let want = refs.iter().find(|r| r.info.pts == pts).expect("ref pts");
                let mean: f64 = want.planes[0]
                    .iter()
                    .zip(y)
                    .map(|(&a, &b)| f64::from(a.abs_diff(b)))
                    .sum::<f64>()
                    / y.len() as f64;
                assert!(mean <= 0.5, "{name} {tag}: corrupt diff {mean:.2}/255");
            };
            // Direct VideoToolbox decoder must never silently return corrupted pixels on back-seek.
            let mut hw = VideoDecoder::open(&clip, Backend::VideoToolbox).expect("vt");
            for at in [0.0, 0.1, 1.31, 0.2, 0.72, 1.8, 0.4] {
                match hw.sample_and_ahead(at) {
                    Ok((shown, ahead)) => {
                        for f in [shown, ahead].into_iter().flatten() {
                            let y = f.surface.read_planes(&f.info).expect("planes")[0].clone();
                            check_planes(f.info.pts, &y, &format!("hw@{at}"));
                        }
                    }
                    Err(e) if hw_must_succeed => panic!("{name} hw@{at}: {e}"),
                    Err(_) => {}
                }
            }
            // Forward cursor with Policy::Fallback seamlessly recovers on open-GOP jumps.
            let (mut fwd, first) =
                open_at(backend.clone(), &clip, Policy::Fallback, 0.0).expect("open_at 0");
            assert!(first.is_some());
            for at in [0.1, 1.31, 0.2, 0.72, 0.4] {
                let f = match fwd.advance(at).expect("advance with fallback") {
                    Advance::New(f) => f,
                    other => panic!(
                        "{name} fwd@{at}: expected Advance::New, got {}",
                        matches!(other, Advance::Same)
                    ),
                };
                let y = f.planes().expect("planes")[0].clone();
                check_planes(f.info().pts, &y, &format!("fwd@{at}"));
            }
        }
    }

    #[test]
    fn forward_step_after_decode_gop_through_returns_next_frame_not_duplicate() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps-bframes.mp4");
        let mut seq = SoftwareDecoder::open(&clip).expect("sw");
        let tb = seq.info().time_base.as_f64();
        let mut refs = Vec::new();
        while let Some(f) = seq.next_frame().expect("next") {
            refs.push(f);
        }
        let target_idx = 20usize;
        let target_s = refs[target_idx].info.pts as f64 * tb;
        let next_s = refs[target_idx + 1].info.pts as f64 * tb;

        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let (mut fwd, _) = open_at(
            backend_for(&importer).expect("backend"),
            &clip,
            Policy::Fallback,
            refs[target_idx + 2].info.pts as f64 * tb,
        )
        .expect("open");
        let mut gop_pts = Vec::new();
        let (next_pts, eof) = fwd
            .decode_gop_through(target_s, |ev| {
                match ev {
                    Some(f) => gop_pts.push(f.info().pts),
                    None => gop_pts.clear(),
                }
                Ok(())
            })
            .expect("decode_gop_through");
        assert!(!eof);
        assert_eq!(gop_pts.last().copied(), Some(refs[target_idx].info.pts));
        assert!((next_pts.expect("next_pts") - next_s).abs() < 1e-6);
        let seeks_after_gop = fwd.seeks();

        let stepped = fwd.advance(next_s).expect("forward step N+1");
        let frame_next = match stepped {
            Advance::New(f) => f,
            Advance::Same => panic!("first forward step after decode_gop_through duplicated N"),
            Advance::Nothing | Advance::Cancelled => panic!("unexpected advance outcome"),
        };
        assert_eq!(frame_next.info().pts, refs[target_idx + 1].info.pts);
        assert_eq!(fwd.seeks(), seeks_after_gop, "step to N+1 must not reseek");
    }
}
