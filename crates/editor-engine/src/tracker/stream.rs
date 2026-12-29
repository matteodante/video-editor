//! Bounded-memory streaming frame sources for 2D point, 4-corner planar, and mask tracking.
//!
//! Streams video luma frames sequentially without retaining all frames in RAM: at most the
//! reference, previous, and current [`GrayPyramid`]s (plus a single lookahead [`MemoryFrame`]
//! during forward sweeps) stay live regardless of clip duration.

use std::path::Path;

use editor_media::decode::{MemoryFrame, SoftwareDecoder};
use editor_types::PixelFormat;

use super::{GrayFrame, GrayPyramid};

impl GrayFrame {
    /// Extracts the Y (luma) plane directly from a decoded FFmpeg [`MemoryFrame`].
    pub fn from_memory_frame(frame: &MemoryFrame) -> Result<Self, String> {
        let mut out = Self {
            width: 0,
            height: 0,
            data: Vec::new(),
        };
        out.fill_from_memory_frame(frame)?;
        Ok(out)
    }

    /// Extracts the Y (luma) plane from `frame` in-place, reusing `self.data`'s heap capacity.
    pub fn fill_from_memory_frame(&mut self, frame: &MemoryFrame) -> Result<(), String> {
        let w = frame.info.width;
        let h = frame.info.height;
        if w == 0 || h == 0 {
            return Err("frame dimensions must be positive".into());
        }
        let count = (w as usize).saturating_mul(h as usize);
        let plane = &frame.planes[0];
        self.data.clear();
        self.data.reserve(count);
        match frame.info.format {
            PixelFormat::Nv12 => {
                if plane.len() < count {
                    return Err(format!(
                        "luma u8 buffer length {} is smaller than {}x{} ({count})",
                        plane.len(),
                        w,
                        h
                    ));
                }
                let inv = 1.0f32 / 255.0;
                self.data
                    .extend(plane[..count].iter().map(|&v| f32::from(v) * inv));
            }
            PixelFormat::P010 | PixelFormat::P210 => {
                if plane.len() < count.saturating_mul(2) {
                    return Err("10-bit luma plane truncated".into());
                }
                let inv = 1.0f32 / 65535.0;
                self.data.extend(
                    plane[..count * 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&bytes| f32::from(u16::from_le_bytes(bytes)) * inv),
                );
            }
        }
        self.width = w;
        self.height = h;
        Ok(())
    }
}

/// Borrowed luma source yielded for one frame during a tracking sweep.
pub(crate) enum FrameRef<'a> {
    Gray(&'a GrayFrame),
    Memory(&'a MemoryFrame),
}

impl FrameRef<'_> {
    pub(crate) fn load_into_pyramid(
        self,
        pyr: &mut GrayPyramid,
        max_levels: u32,
    ) -> Result<(), String> {
        match self {
            Self::Gray(frame) => {
                pyr.rebuild_from(frame, max_levels);
                Ok(())
            }
            Self::Memory(frame) => pyr.rebuild_from_memory_frame(frame, max_levels),
        }
    }
}

/// Abstract frame sequence feeding the point, planar, and mask trackers without requiring
/// all frames to be materialized in memory simultaneously.
pub(crate) trait LumaSpanSource {
    /// Builds the reference frame pyramid and returns `(reference_frame_number, ref_pyramid)`.
    fn build_reference(&mut self, max_levels: u32) -> Result<(i64, GrayPyramid), String>;

    /// Visits every frame strictly after the reference frame in ascending order.
    fn for_each_forward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String>;

    /// Visits every frame strictly before the reference frame in descending order.
    fn for_each_backward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String>;

    /// Hint for pre-sizing the output sample vector.
    fn estimated_len(&self) -> usize;
}

/// Zero-copy [`LumaSpanSource`] over an in-memory `&[GrayFrame]` slice.
pub(crate) struct SliceLumaSource<'a> {
    frames: &'a [GrayFrame],
    start_frame: i64,
    reference_index: usize,
}

impl<'a> SliceLumaSource<'a> {
    pub(crate) fn new(
        frames: &'a [GrayFrame],
        start_frame: i64,
        reference_index: usize,
    ) -> Result<Self, String> {
        if frames.is_empty() {
            return Err("cannot track an empty frame sequence".into());
        }
        if reference_index >= frames.len() {
            return Err(format!(
                "reference frame index {reference_index} out of range (len {})",
                frames.len()
            ));
        }
        Ok(Self {
            frames,
            start_frame,
            reference_index,
        })
    }
}

impl LumaSpanSource for SliceLumaSource<'_> {
    fn build_reference(&mut self, max_levels: u32) -> Result<(i64, GrayPyramid), String> {
        let pyr = GrayPyramid::build(self.frames[self.reference_index].clone(), max_levels);
        Ok((self.start_frame + self.reference_index as i64, pyr))
    }

    fn for_each_forward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        for (idx, frame) in self
            .frames
            .iter()
            .enumerate()
            .skip(self.reference_index + 1)
        {
            on_frame(self.start_frame + idx as i64, FrameRef::Gray(frame))?;
        }
        Ok(())
    }

    fn for_each_backward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        for idx in (0..self.reference_index).rev() {
            on_frame(
                self.start_frame + idx as i64,
                FrameRef::Gray(&self.frames[idx]),
            )?;
        }
        Ok(())
    }

    fn estimated_len(&self) -> usize {
        self.frames.len()
    }
}

/// Sequential forward frame cursor matching [`SoftwareDecoder::frame_at`]'s exact `pts <= t + 5e-7`
/// selection rule while decoding each packet once and holding at most 2 decoded frames (`cur`, `ahead`).
struct ForwardCursor {
    cur: Option<MemoryFrame>,
    ahead: Option<MemoryFrame>,
    eof: bool,
}

impl ForwardCursor {
    /// Seeks `decoder` once to position `cur` at the exact frame `decoder.frame_at(t_sec)` returns,
    /// retaining at most one lookahead frame so subsequent increasing timestamps advance sequentially.
    fn seek_to(decoder: &mut SoftwareDecoder, t_sec: f64) -> Result<Option<Self>, String> {
        let target = t_sec + 5e-7;
        let mut back = 0.0f64;
        loop {
            let from = t_sec - back;
            decoder
                .seek(from)
                .map_err(|e| format!("seek video to {from:.3}s: {e}"))?;
            let Some(first) = decoder
                .next_frame()
                .map_err(|e| format!("decode frame: {e}"))?
            else {
                return Ok(None);
            };
            if first.info.seconds() > target && from > 0.0 && back < 64.0 {
                back = if back == 0.0 { 1.0 } else { back * 2.0 };
                continue;
            }
            if first.info.seconds() > target {
                return Ok(Some(Self {
                    cur: Some(first),
                    ahead: None,
                    eof: false,
                }));
            }
            let mut last = first;
            loop {
                match decoder
                    .next_frame()
                    .map_err(|e| format!("decode frame: {e}"))?
                {
                    None => {
                        return Ok(Some(Self {
                            cur: Some(last),
                            ahead: None,
                            eof: true,
                        }));
                    }
                    Some(frame) => {
                        if frame.info.seconds() <= target {
                            last = frame;
                        } else {
                            return Ok(Some(Self {
                                cur: Some(last),
                                ahead: Some(frame),
                                eof: false,
                            }));
                        }
                    }
                }
            }
        }
    }

    /// Advances forward to the exact frame `decoder.frame_at(t_sec)` returns for monotonic `t_sec`.
    fn advance_to(
        &mut self,
        decoder: &mut SoftwareDecoder,
        t_sec: f64,
    ) -> Result<Option<&MemoryFrame>, String> {
        let target = t_sec + 5e-7;
        if let Some(ref cur) = self.cur
            && cur.info.seconds() > target
        {
            return Ok(self.cur.as_ref());
        }
        loop {
            if self.ahead.is_none() && !self.eof {
                match decoder
                    .next_frame()
                    .map_err(|e| format!("decode frame: {e}"))?
                {
                    Some(frame) => self.ahead = Some(frame),
                    None => {
                        self.eof = true;
                        break;
                    }
                }
            }
            let should_advance = self
                .ahead
                .as_ref()
                .is_some_and(|a| a.info.seconds() <= target);
            if should_advance {
                self.cur = self.ahead.take();
            } else {
                break;
            }
        }
        Ok(self.cur.as_ref())
    }

    fn current(&self) -> Option<&MemoryFrame> {
        self.cur.as_ref()
    }
}

/// Streaming video luma source for [`super::track_point_video`], [`super::track_planar_video`],
/// and [`super::track_mask_video`]. Never retains a `Vec<GrayFrame>` of the video span.
pub(crate) struct VideoLumaSource {
    decoder: SoftwareDecoder,
    fps: f64,
    start_frame: i64,
    end_frame: i64,
    ref_frame: i64,
    forward_cursor: Option<ForwardCursor>,
}

impl VideoLumaSource {
    pub(crate) fn open(
        path: &Path,
        start_frame: i64,
        end_frame: i64,
        reference_frame: i64,
    ) -> Result<Self, String> {
        if end_frame < start_frame {
            return Err("end_frame must be >= start_frame".into());
        }
        let decoder = SoftwareDecoder::open(path).map_err(|e| format!("open video: {e}"))?;
        let fps = decoder
            .info()
            .frame_rate
            .map(editor_types::Rational::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(30.0);
        let ref_frame = reference_frame.clamp(start_frame, end_frame);
        Ok(Self {
            decoder,
            fps,
            start_frame,
            end_frame,
            ref_frame,
            forward_cursor: None,
        })
    }

    fn frame_time(&self, frame: i64) -> f64 {
        (frame.max(0) as f64) / self.fps
    }
}

impl LumaSpanSource for VideoLumaSource {
    fn build_reference(&mut self, max_levels: u32) -> Result<(i64, GrayPyramid), String> {
        let t_ref = self.frame_time(self.ref_frame);
        let Some(cursor) = ForwardCursor::seek_to(&mut self.decoder, t_ref)? else {
            return Err("no video frames decoded in requested span".into());
        };
        let Some(mem) = cursor.current() else {
            return Err("no video frames decoded in requested span".into());
        };
        let base = GrayFrame::from_memory_frame(mem)?;
        let pyr = GrayPyramid::build(base, max_levels);
        self.forward_cursor = Some(cursor);
        Ok((self.ref_frame, pyr))
    }

    fn for_each_forward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.ref_frame >= self.end_frame {
            self.forward_cursor = None;
            return Ok(());
        }
        let mut cursor = match self.forward_cursor.take() {
            Some(c) => c,
            None => {
                let t_ref = self.frame_time(self.ref_frame);
                let Some(c) = ForwardCursor::seek_to(&mut self.decoder, t_ref)? else {
                    return Ok(());
                };
                c
            }
        };
        for f in (self.ref_frame + 1)..=self.end_frame {
            let t_sec = self.frame_time(f);
            let Some(mem) = cursor.advance_to(&mut self.decoder, t_sec)? else {
                break;
            };
            on_frame(f, FrameRef::Memory(mem))?;
        }
        // Drop lookahead MemoryFrames immediately before any backward sweep.
        drop(cursor);
        Ok(())
    }

    fn for_each_backward(
        &mut self,
        on_frame: &mut dyn FnMut(i64, FrameRef<'_>) -> Result<(), String>,
    ) -> Result<(), String> {
        // Release any retained forward cursor frames before seeking backward.
        self.forward_cursor = None;
        for f in (self.start_frame..self.ref_frame).rev() {
            let t_sec = self.frame_time(f);
            let Some(mem) = self
                .decoder
                .frame_at(t_sec)
                .map_err(|e| format!("decode frame {f}: {e}"))?
            else {
                break;
            };
            on_frame(f, FrameRef::Memory(&mem))?;
        }
        Ok(())
    }

    fn estimated_len(&self) -> usize {
        (self.end_frame - self.start_frame + 1).max(1) as usize
    }
}

/// Decodes a bounded video span sequentially using [`ForwardCursor`], avoiding per-frame GOP
/// re-seeks for callers that explicitly request materialized [`GrayFrame`]s.
pub(crate) fn decode_video_luma_span_sequential(
    path: &Path,
    start_frame: i64,
    end_frame: i64,
) -> Result<Vec<GrayFrame>, String> {
    if end_frame < start_frame {
        return Err("end_frame must be >= start_frame".into());
    }
    let mut decoder = SoftwareDecoder::open(path).map_err(|e| format!("open video: {e}"))?;
    let fps = decoder
        .info()
        .frame_rate
        .map(editor_types::Rational::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(30.0);
    let count = (end_frame - start_frame + 1) as usize;
    let mut frames = Vec::with_capacity(count);
    let t0 = (start_frame.max(0) as f64) / fps;
    let Some(mut cursor) = ForwardCursor::seek_to(&mut decoder, t0)? else {
        return Err("no video frames decoded in requested span".into());
    };
    if let Some(mem) = cursor.current() {
        frames.push(GrayFrame::from_memory_frame(mem)?);
    }
    for offset in 1..count {
        let f = start_frame + offset as i64;
        let t_sec = (f.max(0) as f64) / fps;
        let Some(mem) = cursor.advance_to(&mut decoder, t_sec)? else {
            break;
        };
        frames.push(GrayFrame::from_memory_frame(mem)?);
    }
    if frames.is_empty() {
        return Err("no video frames decoded in requested span".into());
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_types::{ColorInfo, FrameInfo, Matrix, Primaries, Range, Rational, Transfer};

    fn make_frame(format: PixelFormat, width: u32, height: u32, y_plane: Vec<u8>) -> MemoryFrame {
        MemoryFrame {
            info: FrameInfo {
                pts: 0,
                time_base: Rational::new(1, 30).unwrap(),
                width,
                height,
                format,
                color: ColorInfo {
                    primaries: Primaries::Bt709,
                    transfer: Transfer::Bt709,
                    matrix: Matrix::Bt709,
                    range: Range::Limited,
                },
            },
            planes: [y_plane, Vec::new()],
        }
    }

    #[test]
    fn fill_from_memory_frame_reserves_full_capacity_when_growing() {
        let mut gray = GrayFrame {
            width: 0,
            height: 0,
            data: Vec::with_capacity(16),
        };
        let small = make_frame(PixelFormat::Nv12, 4, 4, vec![128u8; 16]);
        gray.fill_from_memory_frame(&small).unwrap();
        assert_eq!((gray.width, gray.height, gray.data.len()), (4, 4, 16));

        // Grow from capacity 16 to 24 (previously reserve(24 - 16 = 8) was a no-op after clear()).
        let bigger = make_frame(PixelFormat::Nv12, 6, 4, (0u8..24).collect());
        gray.fill_from_memory_frame(&bigger).unwrap();
        assert_eq!((gray.width, gray.height, gray.data.len()), (6, 4, 24));
        assert!(gray.data.capacity() >= 24);
        assert!((gray.data[23] - 23.0 / 255.0).abs() < 1e-6);

        // Also test P010 growth path.
        let p010_bytes: Vec<u8> = (0u16..32).flat_map(|v| (v * 2048).to_le_bytes()).collect();
        let p010 = make_frame(PixelFormat::P010, 8, 4, p010_bytes);
        gray.fill_from_memory_frame(&p010).unwrap();
        assert_eq!((gray.width, gray.height, gray.data.len()), (8, 4, 32));
        assert!(gray.data.capacity() >= 32);
        assert!((gray.data[1] - 2048.0 / 65535.0).abs() < 1e-6);
    }
}
