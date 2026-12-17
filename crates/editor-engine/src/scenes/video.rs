//! A video file as [`Footage`]: decodes forward, and jumps to a keyframe when one lies on the way.

use super::{Footage, Picture};
use editor_media::cpu_decoder::{CpuDecoder, CpuFrame};
use editor_media::probe::probe_media;
use std::path::{Path, PathBuf};

/// Two times this close are the same picture's, written in different time bases.
const SAME_TIME: f64 = 1e-4;

pub struct VideoFootage {
    path: PathBuf,
    decoder: CpuDecoder,
    duration: f64,
    fps: f64,
    /// Ascending, in seconds.
    keyframes: Vec<f64>,
    /// The file asks to be shown turned by a quarter.
    turned: bool,
    /// The time of the last picture given or passed over, once there is one.
    position: Option<f64>,
    /// The picture after `position`, when finding that one took decoding this one too.
    ahead: Option<CpuFrame>,
}

impl VideoFootage {
    pub fn open(path: &Path) -> Result<Self, String> {
        let probe = probe_media(path).map_err(|e| e.to_string())?;
        if probe.media_type != "video" {
            return Err(format!(
                "{} has no picture to look at: it is {} file",
                path.display(),
                if probe.media_type == "image" {
                    "an image"
                } else {
                    "an audio"
                }
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            decoder: CpuDecoder::open(path).map_err(|e| e.to_string())?,
            duration: probe.duration,
            fps: probe.fps,
            keyframes: probe.keyframe_timestamps,
            turned: (probe.rotation_degrees / 90.0).round() as i64 % 2 != 0,
            position: None,
            ahead: None,
        })
    }

    fn decode_next(&mut self) -> Result<Option<CpuFrame>, String> {
        let frame = match self.ahead.take() {
            Some(frame) => Some(frame),
            None => self.decoder.next_frame().map_err(|e| e.to_string())?,
        };
        if let Some(frame) = &frame {
            self.position = Some(frame.info().seconds());
        }
        Ok(frame)
    }

    fn decode_from(&mut self, seconds: f64) -> Result<Option<CpuFrame>, String> {
        let wanted = seconds - SAME_TIME;
        let on_the_way = self
            .position
            .is_some_and(|at| at < wanted && self.keyframe_at_or_before(seconds) <= at + SAME_TIME);
        if !on_the_way {
            let (sample, ahead) = self
                .decoder
                .sample_and_ahead(seconds)
                .map_err(|e| e.to_string())?;
            self.ahead = ahead;
            if let Some(frame) = sample {
                let at = frame.info().seconds();
                self.position = Some(at);
                if at >= wanted {
                    return Ok(Some(frame));
                }
            }
        }
        while let Some(frame) = self.decode_next()? {
            if frame.info().seconds() >= wanted {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }

    /// VideoToolbox opens some streams it then cannot decode, and fails on the pictures before an open GOP's keyframe
    /// when reading starts there, which FFmpeg's own decoders pass over.
    fn use_software(&mut self) -> Result<(), String> {
        self.decoder = CpuDecoder::open_software(&self.path).map_err(|e| e.to_string())?;
        self.ahead = None;
        self.position = None;
        Ok(())
    }

    fn keyframe_at_or_before(&self, seconds: f64) -> f64 {
        let after = self
            .keyframes
            .partition_point(|&k| k <= seconds + SAME_TIME);
        after
            .checked_sub(1)
            .map_or(f64::NEG_INFINITY, |i| self.keyframes[i])
    }

    fn picture(&self, frame: CpuFrame) -> Result<Picture, String> {
        let (info, planes) = frame.into_planes().map_err(|e| e.to_string())?;
        Picture::from_planes(&info, &planes, self.turned)
    }
}

impl Footage for VideoFootage {
    fn duration_seconds(&self) -> f64 {
        self.duration
    }

    fn fps(&self) -> f64 {
        self.fps
    }

    fn cheapest_near(&self, seconds: f64, within: f64) -> f64 {
        let after = self.keyframes.partition_point(|&k| k < seconds);
        [after.checked_sub(1), Some(after)]
            .into_iter()
            .flatten()
            .filter_map(|index| self.keyframes.get(index).copied())
            .filter(|k| (k - seconds).abs() <= within)
            .min_by(|a, b| (a - seconds).abs().total_cmp(&(b - seconds).abs()))
            .unwrap_or(seconds)
    }

    fn picture_from(&mut self, seconds: f64) -> Result<Option<Picture>, String> {
        let frame = match self.decode_from(seconds) {
            Err(_) if self.decoder.is_hardware() => {
                self.use_software()?;
                self.decode_from(seconds)?
            }
            decoded => decoded?,
        };
        frame.map(|frame| self.picture(frame)).transpose()
    }

    fn next_picture(&mut self) -> Result<Option<Picture>, String> {
        let frame = match self.decode_next() {
            Err(_) if self.decoder.is_hardware() => {
                let reached = self.position;
                self.use_software()?;
                if let Some(reached) = reached {
                    self.decode_from(reached)?;
                }
                self.decode_next()?
            }
            decoded => decoded?,
        };
        frame.map(|frame| self.picture(frame)).transpose()
    }
}
