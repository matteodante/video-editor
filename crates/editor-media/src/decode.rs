use editor_ffmpeg_sys as ff;
use editor_types::{
    ColorInfo, FrameInfo, Matrix, PixelFormat, Primaries, Range, Rational, Transfer,
};
use std::ffi::{CStr, CString, c_void};
use std::fmt;
use std::path::Path;
use std::ptr;

pub const HELD_OUTSIDE_THE_DECODER: usize = 4;
const PTS_MATCH_TOLERANCE_SECONDS: f64 = 1e-4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    VideoToolbox,
    #[cfg(windows)]
    D3d11(D3d11Device),
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
pub struct D3d11Device(ptr::NonNull<c_void>);

#[cfg(windows)]
#[repr(C)]
struct ComTable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[cfg(windows)]
impl D3d11Device {
    pub fn try_take(device: impl editor_types::NativeDecoderDevice) -> Result<Self, DecodeError> {
        ptr::NonNull::new(device.into_raw())
            .map(Self)
            .ok_or_else(|| plain_error("D3d11Device::try_take", "null D3D11 device pointer"))
    }

    fn table(&self) -> &ComTable {
        // SAFETY: a COM object starts with the pointer to its table of functions, which outlives every reference
        unsafe { &**(self.0.as_ptr() as *const *const ComTable) }
    }

    /// The device's pointer, with this value's reference, for FFmpeg to take.
    fn into_raw(self) -> *mut c_void {
        let raw = self.0.as_ptr();
        std::mem::forget(self);
        raw
    }
}

#[cfg(windows)]
impl Clone for D3d11Device {
    fn clone(&self) -> Self {
        // SAFETY: the object is alive while `self` holds its reference
        unsafe { (self.table().add_ref)(self.0.as_ptr()) };
        Self(self.0)
    }
}

#[cfg(windows)]
impl Drop for D3d11Device {
    fn drop(&mut self) {
        // SAFETY: gives back the reference `self` holds
        unsafe { (self.table().release)(self.0.as_ptr()) };
    }
}

// SAFETY: a COM pointer to a multithread-protected D3D11 device, only handed to FFmpeg.
#[cfg(windows)]
unsafe impl Send for D3d11Device {}
#[cfg(windows)]
unsafe impl Sync for D3d11Device {}

/// The head of FFmpeg 9.0.2's `AVD3D11VADeviceContext` (libavutil/hwcontext_d3d11va.h), whose first field is the
/// device: only that field is written, before `av_hwdevice_ctx_init` fills the rest (the immediate context, the video
/// device and context, the default lock).
#[cfg(windows)]
#[repr(C)]
struct D3d11DeviceContextHead {
    device: *mut c_void,
}

/// An FFmpeg D3D11VA device context on the engine's D3D11 device. FFmpeg takes `shared`'s reference and releases it
/// with the context.
///
/// # Safety
/// `shared` is a D3D11 device.
#[cfg(windows)]
pub(crate) unsafe fn d3d11_device_context(
    shared: D3d11Device,
) -> Result<*mut ff::AVBufferRef, DecodeError> {
    // SAFETY: a fresh context; its hwctx is FFmpeg 9.0.2's AVD3D11VADeviceContext, whose first field is the device
    unsafe {
        let mut device = ff::av_hwdevice_ctx_alloc(ff::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        if device.is_null() {
            return Err(plain_error(
                "av_hwdevice_ctx_alloc(d3d11va)",
                "out of memory",
            ));
        }
        let context = (*device).data as *mut ff::AVHWDeviceContext;
        (*((*context).hwctx as *mut D3d11DeviceContextHead)).device = shared.into_raw();
        let r = ff::av_hwdevice_ctx_init(device);
        if r < 0 {
            ff::av_buffer_unref(&mut device);
            return Err(av_error("av_hwdevice_ctx_init(d3d11va)", r));
        }
        Ok(device)
    }
}

#[derive(Debug)]
pub struct DecodeError {
    pub op: &'static str,
    pub code: i32,
    pub message: String,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {} ({})", self.op, self.message, self.code)
    }
}

impl std::error::Error for DecodeError {}

pub(crate) fn av_error(op: &'static str, code: i32) -> DecodeError {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: av_strerror writes at most buf.len() bytes, NUL-terminated.
    unsafe { ff::av_strerror(code, buf.as_mut_ptr(), buf.len()) };
    let message = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    DecodeError { op, code, message }
}

pub(crate) fn plain_error(op: &'static str, message: impl Into<String>) -> DecodeError {
    DecodeError {
        op,
        code: 0,
        message: message.into(),
    }
}

#[derive(Clone, Debug)]
pub struct StreamInfo {
    /// The codec's name from [`VideoDecoder::probe`]; from an open decoder's `info()`, the FFmpeg decoder it opened
    /// (`libdav1d` for AV1 decoded in software, `av1` in hardware).
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub time_base: Rational,
    pub frame_rate: Option<Rational>,
    pub duration_seconds: Option<f64>,
    /// The transfer the stream declares (`Unspecified` where it declares none): what its frames' `color.transfer`
    /// will read, known before a frame is decoded.
    pub transfer: Transfer,
}

pub struct DecodedFrame {
    pub info: FrameInfo,
    pub surface: HwSurface,
}

pub struct HwSurface {
    frame: *mut ff::AVFrame,
}

// SAFETY: the AVFrame is owned by this value alone (a reference of its own, made by av_frame_move_ref), and
// CVPixelBuffers may be used and released from any thread.
unsafe impl Send for HwSurface {}
unsafe impl Sync for HwSurface {}

impl HwSurface {
    #[cfg(target_os = "macos")]
    pub fn cv_pixel_buffer(&self) -> *mut c_void {
        // SAFETY: self.frame is a valid VIDEOTOOLBOX frame for as long as self lives.
        unsafe { (*self.frame).data[3] as *mut c_void }
    }
}

// SAFETY: the frame's platform surface, valid while the AVFrame (owned by self) lives: data[3] is the CVPixelBufferRef
// of a VIDEOTOOLBOX frame; for a D3D11 frame, the address of data[0] (its ID3D11Texture2D), followed by data[1] (its
// array slice).
unsafe impl editor_types::NativeSurface for HwSurface {
    fn raw(&self) -> *mut c_void {
        unsafe {
            if (*self.frame).format == ff::AVPixelFormat::AV_PIX_FMT_D3D11 {
                (*self.frame).data.as_ptr() as *mut c_void
            } else {
                (*self.frame).data[3] as *mut c_void
            }
        }
    }
}

impl HwSurface {
    pub fn read_planes(&self, info: &FrameInfo) -> Result<[Vec<u8>; 2], DecodeError> {
        // SAFETY: the frame is this surface's own hardware frame, alive while `self` lives.
        unsafe { transfer_planes(self.frame, info) }
    }
}

/// A hardware frame's two planes copied to the CPU by `av_hwframe_transfer_data` ([`HwSurface::read_planes`]).
///
/// # Safety
/// `frame` is a live hardware frame of `info`'s size and format.
pub(crate) unsafe fn transfer_planes(
    frame: *const ff::AVFrame,
    info: &FrameInfo,
) -> Result<[Vec<u8>; 2], DecodeError> {
    let bytes = info.format.bytes_per_sample() as usize;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = info.format.chroma_height(info.height) as usize;
    let layout = [(h, w * bytes), (ch, w.div_ceil(2) * 2 * bytes)];
    // SAFETY: a frame allocated here, filled by FFmpeg and freed on every path; rows read inside its planes.
    unsafe {
        let mut sw = ff::av_frame_alloc();
        if sw.is_null() {
            return Err(plain_error("av_frame_alloc", "out of memory"));
        }
        (*sw).format = match info.format {
            PixelFormat::Nv12 => ff::AVPixelFormat::AV_PIX_FMT_NV12,
            PixelFormat::P010 => ff::AVPixelFormat::AV_PIX_FMT_P010LE,
            PixelFormat::P210 => ff::AVPixelFormat::AV_PIX_FMT_P210LE,
        };
        let r = ff::av_hwframe_transfer_data(sw, frame, 0);
        if r < 0 {
            ff::av_frame_free(&mut sw);
            return Err(av_error("av_hwframe_transfer_data", r));
        }
        let mut planes = [Vec::new(), Vec::new()];
        for (plane, (rows, row_bytes)) in layout.into_iter().enumerate() {
            let data = (*sw).data[plane];
            let stride = (*sw).linesize[plane] as usize;
            for y in 0..rows {
                planes[plane]
                    .extend_from_slice(std::slice::from_raw_parts(data.add(y * stride), row_bytes));
            }
        }
        ff::av_frame_free(&mut sw);
        Ok(planes)
    }
}

impl Drop for HwSurface {
    fn drop(&mut self) {
        // SAFETY: the frame was allocated by av_frame_alloc and is freed once.
        unsafe { ff::av_frame_free(&mut self.frame) };
    }
}

pub struct MemoryFrame {
    pub info: FrameInfo,
    pub planes: [Vec<u8>; 2],
}

trait Taken: Sized {
    /// Takes the decoder's frame of `info` out of `frame` (left unreferenced), under the decoder's check `mutation`.
    ///
    /// # Safety
    /// `frame` holds a decoded frame of `info`'s size and format.
    unsafe fn take(
        info: FrameInfo,
        frame: *mut ff::AVFrame,
        mutation: u32,
    ) -> Result<Self, DecodeError>;
    fn pts(&self) -> i64;
}

impl Taken for DecodedFrame {
    unsafe fn take(
        info: FrameInfo,
        frame: *mut ff::AVFrame,
        _mutation: u32,
    ) -> Result<Self, DecodeError> {
        // SAFETY: a frame allocated here takes the decoder's reference; the decoder's own frame is left empty.
        unsafe {
            let owned = ff::av_frame_alloc();
            if owned.is_null() {
                ff::av_frame_unref(frame);
                return Err(plain_error("av_frame_alloc", "out of memory"));
            }
            ff::av_frame_move_ref(owned, frame);
            Ok(DecodedFrame {
                info,
                surface: HwSurface { frame: owned },
            })
        }
    }

    fn pts(&self) -> i64 {
        self.info.pts
    }
}

impl Taken for MemoryFrame {
    unsafe fn take(
        info: FrameInfo,
        frame: *mut ff::AVFrame,
        mutation: u32,
    ) -> Result<Self, DecodeError> {
        // SAFETY: the planes read inside the frame's own rows; the frame is unreferenced on every path.
        unsafe {
            let planes = memory_planes(frame, &info, mutation);
            ff::av_frame_unref(frame);
            Ok(MemoryFrame { info, planes })
        }
    }

    fn pts(&self) -> i64 {
        self.info.pts
    }
}

/// A software frame's planes in the hardware layout ([`MemoryFrame`]): planar 4:2:0 (`yuv420p`, `yuvj420p`,
/// `yuv420p10le`) and 4:2:2 (`yuv422p10le`) interleaved into CbCr, a 10-bit code moved to the high bits of its word;
/// NV12 and P010 copied. The check mutations: 1 a 10-bit code left in the low bits, 2 Cb and Cr swapped.
///
/// Each row is written whole into buffers of the planes' final size, in loops the compiler vectorizes: a 4K
/// `yuv422p10le` frame converts in about 4 ms where pushing sample by sample took 12 (Ryzen 7 9800X3D).
///
/// # Safety
/// `frame` is a live software frame of `info`'s size, in one of the formats `software_format` accepts.
unsafe fn memory_planes(
    frame: *const ff::AVFrame,
    info: &FrameInfo,
    mutation: u32,
) -> [Vec<u8>; 2] {
    let bytes = info.format.bytes_per_sample() as usize;
    let wide = bytes == 2;
    let (w, h) = (info.width as usize, info.height as usize);
    let (cw, ch) = (
        w.div_ceil(2),
        info.format.chroma_height(info.height) as usize,
    );
    // SAFETY: rows read within each plane's linesize and height (the caller's frame)
    unsafe {
        let f = &*frame;
        let row = |plane: usize, y: usize, len: usize| {
            std::slice::from_raw_parts(f.data[plane].add(y * f.linesize[plane] as usize), len)
        };
        let shift: u32 = if mutation == 1 { 0 } else { 6 };
        let planar = f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV420P
            || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P
            || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV420P10LE
            || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV422P10LE;
        let luma_row = w * bytes;
        let mut luma = vec![0u8; luma_row * h];
        for (y, out) in luma.chunks_exact_mut(luma_row.max(1)).enumerate() {
            let r = row(0, y, luma_row);
            if planar && wide {
                shift_words(out, r, shift);
            } else {
                out.copy_from_slice(r);
            }
        }
        let (cb, cr) = if mutation == 2 { (2, 1) } else { (1, 2) };
        let chroma_row = cw * 2 * bytes;
        let mut chroma = vec![0u8; chroma_row * ch];
        for (y, out) in chroma.chunks_exact_mut(chroma_row.max(1)).enumerate() {
            if planar {
                let (u, v) = (row(cb, y, cw * bytes), row(cr, y, cw * bytes));
                if wide {
                    interleave_words(out, u, v, shift);
                } else {
                    interleave_bytes(out, u, v);
                }
            } else if mutation == 2 {
                swap_pairs(out, row(1, y, chroma_row), bytes);
            } else {
                out.copy_from_slice(row(1, y, chroma_row));
            }
        }
        [luma, chroma]
    }
}

fn shift_words(out: &mut [u8], src: &[u8], shift: u32) {
    for (o, s) in out
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(src.as_chunks::<2>().0)
    {
        *o = (u16::from_le_bytes(*s) << shift).to_le_bytes();
    }
}

fn interleave_words(out: &mut [u8], cb: &[u8], cr: &[u8], shift: u32) {
    for ((o, b), r) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(cb.as_chunks::<2>().0)
        .zip(cr.as_chunks::<2>().0)
    {
        let b = (u16::from_le_bytes(*b) << shift).to_le_bytes();
        let r = (u16::from_le_bytes(*r) << shift).to_le_bytes();
        *o = [b[0], b[1], r[0], r[1]];
    }
}

fn interleave_bytes(out: &mut [u8], cb: &[u8], cr: &[u8]) {
    for ((o, &b), &r) in out.as_chunks_mut::<2>().0.iter_mut().zip(cb).zip(cr) {
        *o = [b, r];
    }
}

fn swap_pairs(out: &mut [u8], src: &[u8], size: usize) {
    for (o, pair) in out
        .chunks_exact_mut(2 * size)
        .zip(src.chunks_exact(2 * size))
    {
        o[..size].copy_from_slice(&pair[size..]);
        o[size..].copy_from_slice(&pair[..size]);
    }
}

fn software_format(format: ff::AVPixelFormat::Type) -> Option<PixelFormat> {
    use ff::AVPixelFormat as F;
    match format {
        F::AV_PIX_FMT_YUV420P | F::AV_PIX_FMT_YUVJ420P | F::AV_PIX_FMT_NV12 => {
            Some(PixelFormat::Nv12)
        }
        F::AV_PIX_FMT_YUV420P10LE | F::AV_PIX_FMT_P010LE => Some(PixelFormat::P010),
        F::AV_PIX_FMT_YUV422P10LE | F::AV_PIX_FMT_P210LE => Some(PixelFormat::P210),
        _ => None,
    }
}

type Found<T> = (Option<T>, Option<T>, Option<T>);

/// How a stream's length-prefixed packets (an MP4's `hvcC` / `avcC` layout) mark a picture no other picture predicts
/// from. Such a picture before a seek's target is not decoded once a later picture, still at or before the target, is
/// read: a seek into a camera's 4K HEVC GOP whose every other picture is one decodes half its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unreferenced {
    /// A sub-layer non-reference picture (TRAIL_N, TSA_N, STSA_N, RADL_N, RASL_N) is predicted from only by pictures
    /// of a higher temporal sub-layer: at or above the top sub-layer the SPS declares, the record's temporal layer
    /// count and the highest TemporalId the stream has shown (an SPS can declare fewer sub-layers than the stream
    /// carries), none is.
    Hevc { length_size: usize, top_layer: u8 },
    /// A picture whose slices all carry `nal_ref_idc` 0.
    H264 { length_size: usize },
}

impl Unreferenced {
    fn of(codec: ff::AVCodecID::Type, extradata: &[u8]) -> Option<Self> {
        if extradata.first() != Some(&1) {
            return None;
        }
        match codec {
            ff::AVCodecID::AV_CODEC_ID_HEVC => Some(Self::Hevc {
                length_size: usize::from(*extradata.get(21)? & 3) + 1,
                // numTemporalLayers, 0 when unknown
                top_layer: hvcc_max_sub_layers_minus1(extradata)?
                    .max(((*extradata.get(21)? >> 3) & 7).saturating_sub(1)),
            }),
            ff::AVCodecID::AV_CODEC_ID_H264 => Some(Self::H264 {
                length_size: usize::from(*extradata.get(4)? & 3) + 1,
            }),
            _ => None,
        }
    }

    /// Inspects every NAL in `packet`, raising `highest` for every HEVC VCL NAL read. Returns `Some(lowest_temporal)`
    /// when every picture slice in `packet` is sub-layer non-reference (HEVC) or has `nal_ref_idc == 0` (H.264,
    /// returning `Some(0)`) and no parameter set, extra layer or unparsed unit is present.
    fn inspect(self, packet: &[u8], highest: &mut u8) -> Option<u8> {
        let length_size = match self {
            Self::Hevc { length_size, .. } | Self::H264 { length_size } => length_size,
        };
        let mut rest = packet;
        let mut slices = 0;
        let mut lowest = u8::MAX;
        let mut unreferenced = true;
        while !rest.is_empty() {
            let (size, tail) = rest.split_at_checked(length_size)?;
            let size = size.iter().fold(0usize, |n, &b| (n << 8) | usize::from(b));
            let (nal, tail) = tail.split_at_checked(size)?;
            rest = tail;
            match self {
                Self::Hevc { .. } => {
                    let [b0, b1, ..] = *nal else { return None };
                    let kind = (b0 >> 1) & 0x3f;
                    let layer = ((b0 & 1) << 5) | (b1 >> 3);
                    let temporal = (b1 & 7).saturating_sub(1);
                    if kind < 32 {
                        *highest = (*highest).max(temporal);
                    }
                    match kind {
                        0 | 2 | 4 | 6 | 8 | 10 | 12 | 14 if layer == 0 => {
                            slices += 1;
                            lowest = lowest.min(temporal);
                        }
                        35 | 38..=40 if layer == 0 => {}
                        _ => unreferenced = false,
                    }
                }
                Self::H264 { .. } => {
                    let [b0, ..] = *nal else { return None };
                    match b0 & 0x1f {
                        1..=4 if b0 & 0x60 == 0 => {
                            slices += 1;
                            lowest = 0;
                        }
                        6 | 9 | 12 => {}
                        _ => return None,
                    }
                }
            }
        }
        (unreferenced && slices > 0).then_some(lowest)
    }

    fn is_top_sublayer(self, lowest: u8, highest: u8) -> bool {
        match self {
            Self::Hevc { top_layer, .. } => lowest >= top_layer.max(highest),
            Self::H264 { .. } => true,
        }
    }

    /// Whether every picture slice in `packet` is unreferenced; a packet that also carries a parameter set, an end of
    /// sequence, another layer or anything unparsed is not. `highest` is the highest HEVC TemporalId read so far on the
    /// stream, raised by this packet's.
    #[cfg(test)]
    fn marks(self, packet: &[u8], highest: &mut u8) -> bool {
        self.inspect(packet, highest)
            .is_some_and(|lowest| self.is_top_sublayer(lowest, *highest))
    }
}

/// Maximum `max_sub_layers_minus1` across VPS and SPS units in an `hvcC` record (requiring at least one SPS).
fn hvcc_max_sub_layers_minus1(hvcc: &[u8]) -> Option<u8> {
    let mut at = 23;
    let mut max_sub: u8 = 0;
    let mut found_sps = false;
    for _ in 0..*hvcc.get(22)? {
        let kind = hvcc.get(at)? & 0x3f;
        let count = u16::from_be_bytes([*hvcc.get(at + 1)?, *hvcc.get(at + 2)?]);
        at += 3;
        for _ in 0..count {
            let size = usize::from(u16::from_be_bytes([*hvcc.get(at)?, *hvcc.get(at + 1)?]));
            at += 2;
            if kind == 32 && size >= 4 {
                max_sub = max_sub.max((*hvcc.get(at + 3)? >> 1) & 7);
            } else if kind == 33 && size >= 3 {
                found_sps = true;
                max_sub = max_sub.max((*hvcc.get(at + 2)? >> 1) & 7);
            }
            at += size;
        }
    }
    found_sps.then_some(max_sub)
}

/// The packet `feed` holds back while deciding whether a seek needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Nothing,
    /// An unreferenced picture before the target, with its lowest slice TemporalId (`0` for H.264): dropped when the
    /// next picture read is later, still at or before the target, and does not reveal a higher temporal sub-layer.
    Unreferenced {
        temporal: u8,
    },
    /// The packet to send next, read while deciding on an `Unreferenced` one.
    Next,
}

/// Decision for the packet `feed` just read from the demuxer, given any packet already held in `self.held`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeedStep {
    /// Drop `held` (incrementing `skipped`), then hold `packet` as `Held::Unreferenced`.
    DropHeldAndHoldPacket { temporal: u8 },
    /// Drop `held` (incrementing `skipped`), then send `packet`.
    DropHeldAndSendPacket,
    /// Send `held`, then hold `packet` as `Held::Next`.
    SendHeldAndQueueNext,
    /// No held packet: hold `packet` as `Held::Unreferenced`.
    HoldPacket { temporal: u8 },
    /// No held packet: send `packet` directly.
    SendPacket,
}

/// Pure packet-gating step shared by [`VideoDecoder::feed`] and its unit tests: inspects `packet` for its temporal
/// sub-layer *before* deciding whether to drop a held unreferenced picture so a later packet revealing a higher
/// sub-layer never drops a picture it may predict from.
#[allow(clippy::too_many_arguments)]
fn decide_feed_step(
    unreferenced: Option<Unreferenced>,
    highest_temporal: &mut u8,
    skip_before: Option<f64>,
    time_base: f64,
    holding: Held,
    held_pts: i64,
    packet_pts: i64,
    packet_data: &[u8],
) -> FeedStep {
    let packet_lowest = if !packet_data.is_empty() {
        unreferenced.and_then(|layout| layout.inspect(packet_data, highest_temporal))
    } else {
        None
    };
    let packet_skippable = packet_lowest.filter(|&lowest| {
        let is_top =
            unreferenced.is_some_and(|layout| layout.is_top_sublayer(lowest, *highest_temporal));
        let before = packet_pts != ff::AV_NOPTS_VALUE
            && skip_before.is_some_and(|target| packet_pts as f64 * time_base < target);
        is_top && before
    });
    if let Held::Unreferenced { temporal } = holding {
        let held_still_top =
            unreferenced.is_some_and(|layout| layout.is_top_sublayer(temporal, *highest_temporal));
        let superseded = packet_pts != ff::AV_NOPTS_VALUE
            && packet_pts > held_pts
            && skip_before.is_some_and(|target| packet_pts as f64 * time_base <= target);
        if held_still_top && superseded {
            return match packet_skippable {
                Some(t) => FeedStep::DropHeldAndHoldPacket { temporal: t },
                None => FeedStep::DropHeldAndSendPacket,
            };
        }
        return FeedStep::SendHeldAndQueueNext;
    }
    match packet_skippable {
        Some(t) => FeedStep::HoldPacket { temporal: t },
        None => FeedStep::SendPacket,
    }
}

pub struct VideoDecoder {
    format: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    packet: *mut ff::AVPacket,
    frame: *mut ff::AVFrame,
    stream_index: i32,
    info: StreamInfo,
    draining: bool,
    finished: bool,
    has_decoded: bool,
    at_start: bool,
    software: bool,
    mutation: u32,
    unreferenced: Option<Unreferenced>,
    /// The highest HEVC TemporalId read on the stream so far.
    highest_temporal: u8,
    /// The target, in seconds, of the seek decoding now: an unreferenced picture before it can be left undecoded.
    skip_before: Option<f64>,
    held: *mut ff::AVPacket,
    holding: Held,
    /// Pictures a seek left undecoded, for the tests.
    skipped: u64,
}

// SAFETY: the FFmpeg contexts are owned by this value and used from one thread at a time (&mut self).
unsafe impl Send for VideoDecoder {}

static LIVE_DECODERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn live_decoders() -> usize {
    LIVE_DECODERS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Two 64x64 frames of the testsrc2 test clip in HEVC Main 10, as the editor's own exporter writes them (1.8 KB).
#[cfg(target_os = "macos")]
const WARMUP_CLIP: &[u8] = include_bytes!("../assets/decode-warmup.mp4");

/// Decodes one frame of a tiny clip with VideoToolbox, once per process, so the first clip a user opens does not pay
/// for starting the hardware decoder: in the app on an M4, a 4K HEVC first frame took 147 ms in a process that had not
/// decoded yet and 73 ms after one decode had run. The clip goes through a temporary file, removed at once.
#[cfg(target_os = "macos")]
pub fn prewarm_hardware_decoder() -> Result<(), DecodeError> {
    static RAN: std::sync::Once = std::sync::Once::new();
    let mut result = Ok(());
    RAN.call_once(|| {
        let path =
            std::env::temp_dir().join(format!("editor-decode-warmup-{}.mp4", std::process::id()));
        result = std::fs::write(&path, WARMUP_CLIP)
            .map_err(|e| plain_error("prewarm", e.to_string()))
            .and_then(|()| VideoDecoder::open(&path, Backend::VideoToolbox))
            .and_then(|mut decoder| decoder.next_frame().map(drop));
        let _ = std::fs::remove_file(&path);
    });
    result
}

pub struct SoftwareDecoder(VideoDecoder);

impl SoftwareDecoder {
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        VideoDecoder::open_as(path, None, HELD_OUTSIDE_THE_DECODER).map(SoftwareDecoder)
    }

    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.0.mutation = mutation;
        self
    }

    pub fn info(&self) -> &StreamInfo {
        &self.0.info
    }

    pub fn next_frame(&mut self) -> Result<Option<MemoryFrame>, DecodeError> {
        self.0.next_of()
    }

    pub fn frame_at(&mut self, seconds: f64) -> Result<Option<MemoryFrame>, DecodeError> {
        let (last, first) = self.0.last_at_or_before(seconds, seconds + 5e-7)?;
        Ok(last.or(first))
    }

    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<MemoryFrame>, DecodeError> {
        let (last, first) = self
            .0
            .last_at_or_before(seconds, seconds + PTS_MATCH_TOLERANCE_SECONDS)?;
        Ok(last.or(first))
    }

    pub fn sample_and_ahead(
        &mut self,
        seconds: f64,
    ) -> Result<(Option<MemoryFrame>, Option<MemoryFrame>), DecodeError> {
        let (last, first, ahead) = self
            .0
            .last_and_ahead(seconds, seconds + PTS_MATCH_TOLERANCE_SECONDS)?;
        Ok((last.or(first), ahead))
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), DecodeError> {
        self.0.seek(seconds)
    }

    pub fn set_skip_nonkey(&mut self, skip_nonkey: bool) {
        self.0.set_skip_nonkey(skip_nonkey)
    }

    /// Decodes every frame from the keyframe at or before `seconds` through the last frame at or before
    /// `seconds + PTS_MATCH_TOLERANCE_SECONDS` without skipping unreferenced pictures, invoking `on_frame` for each.
    /// Returns `(next_pts_seconds, reached_eof)`.
    pub fn decode_gop_through(
        &mut self,
        seconds: f64,
        on_frame: impl FnMut(MemoryFrame) -> Result<(), String>,
    ) -> Result<(Option<f64>, bool), DecodeError> {
        self.0.decode_gop_through_of(seconds, on_frame)
    }
}

unsafe extern "C" fn pick_videotoolbox(
    _ctx: *mut ff::AVCodecContext,
    formats: *const ff::AVPixelFormat::Type,
) -> ff::AVPixelFormat::Type {
    let mut p = formats;
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE.
    unsafe {
        while *p != ff::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p == ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
                return *p;
            }
            p = p.add(1);
        }
    }
    ff::AVPixelFormat::AV_PIX_FMT_NONE
}

#[cfg(windows)]
unsafe extern "C" fn pick_d3d11(
    _ctx: *mut ff::AVCodecContext,
    formats: *const ff::AVPixelFormat::Type,
) -> ff::AVPixelFormat::Type {
    let mut p = formats;
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE.
    unsafe {
        while *p != ff::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p == ff::AVPixelFormat::AV_PIX_FMT_D3D11 {
                return *p;
            }
            p = p.add(1);
        }
    }
    ff::AVPixelFormat::AV_PIX_FMT_NONE
}

pub(crate) fn checked_build() -> Result<(), DecodeError> {
    static CHECK: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    CHECK
        .get_or_init(|| ff::check::verify_build().map(|_| ()))
        .clone()
        .map_err(|e| plain_error("ffmpeg", e))
}

impl VideoDecoder {
    pub fn probe(path: &Path) -> Result<StreamInfo, DecodeError> {
        checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain_error("probe", "path has a NUL"))?;
        // SAFETY: open, read and close one format context; every pointer is checked and the context closed on every path.
        unsafe {
            let mut format: *mut ff::AVFormatContext = ptr::null_mut();
            let r =
                ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_open_input", r));
            }
            let described = (|| {
                let r = ff::avformat_find_stream_info(format, ptr::null_mut());
                if r < 0 {
                    return Err(av_error("avformat_find_stream_info", r));
                }
                let mut codec: *const ff::AVCodec = ptr::null();
                let index = ff::av_find_best_stream(
                    format,
                    ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                    -1,
                    -1,
                    &mut codec,
                    0,
                );
                if index < 0 {
                    return Err(av_error("av_find_best_stream", index));
                }
                let stream = *(*format).streams.add(index as usize);
                let params = (*stream).codecpar;
                let tb = (*stream).time_base;
                let rate = (*stream).avg_frame_rate;
                let duration = if (*stream).duration > 0 {
                    Some((*stream).duration as f64 * tb.num as f64 / tb.den as f64)
                } else if (*format).duration > 0 {
                    Some((*format).duration as f64 / ff::AV_TIME_BASE as f64)
                } else {
                    None
                };
                Ok(StreamInfo {
                    codec: if codec.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(ff::avcodec_get_name((*params).codec_id))
                            .to_string_lossy()
                            .into_owned()
                    },
                    width: (*params).width as u32,
                    height: (*params).height as u32,
                    time_base: Rational::new(tb.num as i64, tb.den as i64)
                        .ok_or_else(|| plain_error("probe", "zero time base"))?,
                    frame_rate: Rational::new(rate.num as i64, rate.den as i64)
                        .filter(|r| r.num > 0),
                    duration_seconds: duration,
                    transfer: transfer((*params).color_trc),
                })
            })();
            ff::avformat_close_input(&mut format);
            described
        }
    }

    pub fn open(path: &Path, backend: Backend) -> Result<Self, DecodeError> {
        Self::open_as(path, Some(backend), HELD_OUTSIDE_THE_DECODER)
    }

    /// Opens a hardware-accelerated decoder whose external surface pool retention
    /// is capped at `max_held_surfaces` (clamped to [`HELD_OUTSIDE_THE_DECODER`]).
    pub fn open_with_surface_cap(
        path: &Path,
        backend: Backend,
        max_held_surfaces: usize,
    ) -> Result<Self, DecodeError> {
        Self::open_as(
            path,
            Some(backend),
            max_held_surfaces.clamp(1, HELD_OUTSIDE_THE_DECODER),
        )
    }

    fn open_as(
        path: &Path,
        backend: Option<Backend>,
        max_held_surfaces: usize,
    ) -> Result<Self, DecodeError> {
        #[cfg(not(windows))]
        let _ = max_held_surfaces;
        checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain_error("open", "path has a NUL"))?;
        let mut decoder = VideoDecoder {
            format: ptr::null_mut(),
            codec: ptr::null_mut(),
            packet: ptr::null_mut(),
            frame: ptr::null_mut(),
            stream_index: -1,
            info: StreamInfo {
                codec: String::new(),
                width: 0,
                height: 0,
                time_base: Rational { num: 0, den: 1 },
                frame_rate: None,
                duration_seconds: None,
                transfer: Transfer::Unspecified,
            },
            draining: false,
            finished: false,
            has_decoded: false,
            at_start: true,
            software: backend.is_none(),
            mutation: 0,
            unreferenced: None,
            highest_temporal: 0,
            skip_before: None,
            held: ptr::null_mut(),
            holding: Held::Nothing,
            skipped: 0,
        };
        LIVE_DECODERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: standard FFmpeg open sequence; every pointer is checked, and Drop frees whatever was made.
        unsafe {
            let r = ff::avformat_open_input(
                &mut decoder.format,
                c_path.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
            );
            if r < 0 {
                return Err(av_error("avformat_open_input", r));
            }
            if !Self::stream_header_complete(decoder.format) {
                let r = ff::avformat_find_stream_info(decoder.format, ptr::null_mut());
                if r < 0 {
                    return Err(av_error("avformat_find_stream_info", r));
                }
            }
            let mut codec_ptr: *const ff::AVCodec = ptr::null();
            let index = ff::av_find_best_stream(
                decoder.format,
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                &mut codec_ptr,
                0,
            );
            if index < 0 {
                return Err(av_error("av_find_best_stream", index));
            }
            decoder.stream_index = index;
            let stream = *(*decoder.format).streams.add(index as usize);
            let params = (*stream).codecpar;
            if backend.is_some() {
                // The hwaccels live in FFmpeg's own decoder, the one named after the codec. A library decoder linked
                // in for software decoding is registered ahead of it (libdav1d for AV1) and would be picked instead.
                let own =
                    ff::avcodec_find_decoder_by_name(ff::avcodec_get_name((*params).codec_id));
                if !own.is_null() {
                    codec_ptr = own;
                }
            }
            decoder.codec = ff::avcodec_alloc_context3(codec_ptr);
            if decoder.codec.is_null() {
                return Err(plain_error("avcodec_alloc_context3", "out of memory"));
            }
            let r = ff::avcodec_parameters_to_context(decoder.codec, params);
            if r < 0 {
                return Err(av_error("avcodec_parameters_to_context", r));
            }
            match backend {
                None => (*decoder.codec).thread_count = 0,
                Some(Backend::VideoToolbox) => {
                    (*decoder.codec).thread_count = 1;
                    let mut device: *mut ff::AVBufferRef = ptr::null_mut();
                    let r = ff::av_hwdevice_ctx_create(
                        &mut device,
                        ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                        ptr::null(),
                        ptr::null_mut(),
                        0,
                    );
                    if r < 0 {
                        return Err(av_error("av_hwdevice_ctx_create(videotoolbox)", r));
                    }
                    (*decoder.codec).hw_device_ctx = device;
                    (*decoder.codec).get_format = Some(pick_videotoolbox);
                }
                #[cfg(windows)]
                Some(Backend::D3d11(shared)) => {
                    (*decoder.codec).thread_count = 1;
                    (*decoder.codec).hw_device_ctx = d3d11_device_context(shared)?;
                    (*decoder.codec).get_format = Some(pick_d3d11);
                    // D3D11VA decodes into a pool of surfaces fixed now: room for the frames a caller holds besides
                    // the decoder's own references
                    (*decoder.codec).extra_hw_frames =
                        max_held_surfaces.min(HELD_OUTSIDE_THE_DECODER) as i32;
                }
            }
            (*decoder.codec).pkt_timebase = (*stream).time_base;
            let r = ff::avcodec_open2(decoder.codec, codec_ptr, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avcodec_open2", r));
            }
            decoder.packet = ff::av_packet_alloc();
            decoder.held = ff::av_packet_alloc();
            decoder.frame = ff::av_frame_alloc();
            if decoder.packet.is_null() || decoder.held.is_null() || decoder.frame.is_null() {
                return Err(plain_error("av_packet_alloc", "out of memory"));
            }
            let extradata = if (*params).extradata.is_null() || (*params).extradata_size <= 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts((*params).extradata, (*params).extradata_size as usize)
            };
            decoder.unreferenced = Unreferenced::of((*params).codec_id, extradata);
            let tb = (*stream).time_base;
            let rate = (*stream).avg_frame_rate;
            let duration = if (*stream).duration > 0 {
                Some((*stream).duration as f64 * tb.num as f64 / tb.den as f64)
            } else if (*decoder.format).duration > 0 {
                Some((*decoder.format).duration as f64 / ff::AV_TIME_BASE as f64)
            } else {
                None
            };
            decoder.info = StreamInfo {
                codec: CStr::from_ptr((*codec_ptr).name)
                    .to_string_lossy()
                    .into_owned(),
                width: (*params).width as u32,
                height: (*params).height as u32,
                time_base: Rational::new(tb.num as i64, tb.den as i64)
                    .ok_or_else(|| plain_error("open", "zero time base"))?,
                frame_rate: Rational::new(rate.num as i64, rate.den as i64).filter(|r| r.num > 0),
                duration_seconds: duration,
                transfer: transfer((*params).color_trc),
            };
        }
        Ok(decoder)
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    pub fn next_frame(&mut self) -> Result<Option<DecodedFrame>, DecodeError> {
        self.next_of()
    }

    fn next_of<T: Taken>(&mut self) -> Result<Option<T>, DecodeError> {
        if self.finished {
            return Ok(None);
        }
        // SAFETY: send/receive loop on contexts this value owns.
        unsafe {
            loop {
                let r = ff::avcodec_receive_frame(self.codec, self.frame);
                if r == 0 {
                    return self.take_frame().map(Some);
                }
                if r == ff::AVERROR_EOF {
                    self.finished = true;
                    return Ok(None);
                }
                if r != ff::AVERROR_EAGAIN {
                    return Err(av_error("avcodec_receive_frame", r));
                }
                if self.draining {
                    self.finished = true;
                    return Ok(None);
                }
                self.feed()?;
            }
        }
    }

    /// Sends the stream's next packet, or the flush at its end. During a seek (`skip_before`) an unreferenced picture
    /// before the target is held until the next packet shows whether a later picture also comes at or before it without
    /// revealing a higher HEVC temporal sub-layer: then it is dropped, as no picture predicts from it and the seek's
    /// frame is a later one.
    unsafe fn feed(&mut self) -> Result<(), DecodeError> {
        unsafe {
            if self.holding == Held::Next {
                self.holding = Held::Nothing;
                return self.send(self.held);
            }
            loop {
                let r = ff::av_read_frame(self.format, self.packet);
                if r == ff::AVERROR_EOF {
                    if matches!(self.holding, Held::Unreferenced { .. }) {
                        self.holding = Held::Nothing;
                        return self.send(self.held);
                    }
                    self.draining = true;
                    let r = ff::avcodec_send_packet(self.codec, ptr::null());
                    if r < 0 && r != ff::AVERROR_EOF {
                        return Err(av_error("avcodec_send_packet(flush)", r));
                    }
                    return Ok(());
                }
                if r < 0 {
                    return Err(av_error("av_read_frame", r));
                }
                self.at_start = false;
                if (*self.packet).stream_index != self.stream_index {
                    ff::av_packet_unref(self.packet);
                    continue;
                }
                let p = &*self.packet;
                let data = if p.data.is_null() || p.size <= 0 {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(p.data, p.size as usize)
                };
                let step = decide_feed_step(
                    self.unreferenced,
                    &mut self.highest_temporal,
                    self.skip_before,
                    self.info.time_base.as_f64(),
                    self.holding,
                    (*self.held).pts,
                    p.pts,
                    data,
                );
                match step {
                    FeedStep::DropHeldAndHoldPacket { temporal } => {
                        ff::av_packet_unref(self.held);
                        self.skipped += 1;
                        ff::av_packet_move_ref(self.held, self.packet);
                        self.holding = Held::Unreferenced { temporal };
                        continue;
                    }
                    FeedStep::DropHeldAndSendPacket => {
                        ff::av_packet_unref(self.held);
                        self.holding = Held::Nothing;
                        self.skipped += 1;
                        return self.send(self.packet);
                    }
                    FeedStep::SendHeldAndQueueNext => {
                        let sent = self.send(self.held);
                        ff::av_packet_move_ref(self.held, self.packet);
                        self.holding = Held::Next;
                        return sent;
                    }
                    FeedStep::HoldPacket { temporal } => {
                        ff::av_packet_move_ref(self.held, self.packet);
                        self.holding = Held::Unreferenced { temporal };
                        continue;
                    }
                    FeedStep::SendPacket => return self.send(self.packet),
                }
            }
        }
    }

    /// Sends `packet` to the decoder and empties it.
    unsafe fn send(&mut self, packet: *mut ff::AVPacket) -> Result<(), DecodeError> {
        unsafe {
            let sent = ff::avcodec_send_packet(self.codec, packet);
            ff::av_packet_unref(packet);
            if sent < 0 {
                return Err(av_error("avcodec_send_packet", sent));
            }
        }
        self.has_decoded = true;
        Ok(())
    }

    /// True when the container header alone (e.g. an MP4 `moov` atom) already populated all video stream parameters so
    /// `avformat_find_stream_info` does not need to read initial packets from disk before the first seek.
    unsafe fn stream_header_complete(format: *mut ff::AVFormatContext) -> bool {
        unsafe {
            let index = ff::av_find_best_stream(
                format,
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            );
            if index < 0 {
                return false;
            }
            let stream = *(*format).streams.add(index as usize);
            let params = (*stream).codecpar;
            if params.is_null() {
                return false;
            }
            let tb = (*stream).time_base;
            let rate = (*stream).avg_frame_rate;
            if (*params).width <= 0
                || (*params).height <= 0
                || (*params).codec_id == ff::AVCodecID::AV_CODEC_ID_NONE
                || tb.num <= 0
                || tb.den <= 0
                || rate.num <= 0
                || rate.den <= 0
            {
                return false;
            }
            let needs_extradata = matches!(
                (*params).codec_id,
                ff::AVCodecID::AV_CODEC_ID_H264 | ff::AVCodecID::AV_CODEC_ID_HEVC
            );
            !(needs_extradata && ((*params).extradata.is_null() || (*params).extradata_size <= 0))
        }
    }

    unsafe fn take_frame<T: Taken>(&mut self) -> Result<T, DecodeError> {
        unsafe {
            let f = self.frame;
            let name = |format: ff::AVPixelFormat::Type| {
                let name = ff::av_get_pix_fmt_name(format);
                if name.is_null() {
                    "?".to_string()
                } else {
                    CStr::from_ptr(name).to_string_lossy().into_owned()
                }
            };
            let hardware = (*f).format == ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX
                || (*f).format == ff::AVPixelFormat::AV_PIX_FMT_D3D11;
            let format = if self.software {
                match software_format((*f).format) {
                    Some(format) => format,
                    None => {
                        let layout = name((*f).format);
                        ff::av_frame_unref(f);
                        return Err(plain_error(
                            "decode",
                            format!("the software frame's layout {layout} is not handled yet"),
                        ));
                    }
                }
            } else {
                if !hardware {
                    ff::av_frame_unref(f);
                    return Err(plain_error(
                        "decode",
                        "the decoder gave a software frame where a hardware one was asked for",
                    ));
                }
                let frames_ctx = (*f).hw_frames_ctx;
                if frames_ctx.is_null() {
                    ff::av_frame_unref(f);
                    return Err(plain_error(
                        "decode",
                        "a hardware frame without hw_frames_ctx",
                    ));
                }
                let sw = (*((*frames_ctx).data as *const ff::AVHWFramesContext)).sw_format;
                match sw {
                    ff::AVPixelFormat::AV_PIX_FMT_NV12 => PixelFormat::Nv12,
                    ff::AVPixelFormat::AV_PIX_FMT_P010LE => PixelFormat::P010,
                    ff::AVPixelFormat::AV_PIX_FMT_P210LE => PixelFormat::P210,
                    other => {
                        let layout = name(other);
                        ff::av_frame_unref(f);
                        return Err(plain_error(
                            "decode",
                            format!("the hardware frame's layout {layout} is not handled yet"),
                        ));
                    }
                }
            };
            let full_layout = (*f).format == ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P;
            let pts = if (*f).best_effort_timestamp != ff::AV_NOPTS_VALUE {
                (*f).best_effort_timestamp
            } else {
                (*f).pts
            };
            let info = FrameInfo {
                pts,
                time_base: self.info.time_base,
                width: (*f).width as u32,
                height: (*f).height as u32,
                format,
                color: ColorInfo {
                    primaries: primaries((*f).color_primaries),
                    transfer: transfer((*f).color_trc),
                    matrix: matrix((*f).colorspace),
                    range: if full_layout {
                        Range::Full
                    } else {
                        range((*f).color_range)
                    },
                },
            };
            T::take(info, f, self.mutation)
        }
    }

    pub fn frame_at(&mut self, seconds: f64) -> Result<Option<DecodedFrame>, DecodeError> {
        let (last, first) = self.last_at_or_before(seconds, seconds + 5e-7)?;
        Ok(last.or(first))
    }

    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<DecodedFrame>, DecodeError> {
        let (last, first) =
            self.last_at_or_before(seconds, seconds + PTS_MATCH_TOLERANCE_SECONDS)?;
        Ok(last.or(first))
    }

    /// The last frame whose time is at or before `target` seconds, decoding forward from a keyframe before `seconds`,
    /// and, when there is none (the request is before the stream's first frame), the first frame decoded. A keyframe
    /// found by the seek may still come after `seconds` in presentation (an index by decoding time, or an open GOP whose
    /// leading pictures the decoder drops after a seek): then the seek goes further back, a second, two, four, ...,
    /// until a frame at or before `target` comes first or the stream's start is reached. The seek uses the container's
    /// own index (an MP4's sample table, read with its header), never a scan of the file's packets: that reads the
    /// whole file before the first frame (0.4 s for a 2.3 GB 4K clip already in the page cache).
    fn last_at_or_before<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
    ) -> Result<(Option<T>, Option<T>), DecodeError> {
        let (last, first, _) = self.last_and_ahead(seconds, target)?;
        Ok((last, first))
    }

    pub fn set_skip_nonkey(&mut self, skip_nonkey: bool) {
        // SAFETY: `self.codec` is a live AVCodecContext owned by self.
        unsafe {
            (*self.codec).skip_frame = if skip_nonkey {
                ff::AVDiscard::AVDISCARD_NONKEY
            } else {
                ff::AVDiscard::AVDISCARD_DEFAULT
            };
        }
    }

    fn last_and_ahead<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
    ) -> Result<Found<T>, DecodeError> {
        self.skip_before = Some(target);
        let found = self.find_last_and_ahead(seconds, target);
        self.skip_before = None;
        found
    }

    fn find_last_and_ahead<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
    ) -> Result<Found<T>, DecodeError> {
        let tb = self.info.time_base.as_f64();
        let mut back = 0.0;
        loop {
            let from = seconds - back;
            self.seek(from)?;
            let Some(first) = self.next_of::<T>()? else {
                return Ok((None, None, None));
            };
            if first.pts() as f64 * tb > target && from > self.start_seconds() {
                back = if back == 0.0 { 1.0 } else { back * 2.0 };
                continue;
            }
            if first.pts() as f64 * tb > target {
                return Ok((None, Some(first), None));
            }
            let mut last = first;
            while let Some(frame) = self.next_of::<T>()? {
                if frame.pts() as f64 * tb <= target {
                    last = frame;
                } else {
                    return Ok((Some(last), None, Some(frame)));
                }
            }
            return Ok((Some(last), None, None));
        }
    }

    pub fn sample_and_ahead(
        &mut self,
        seconds: f64,
    ) -> Result<(Option<DecodedFrame>, Option<DecodedFrame>), DecodeError> {
        let (last, first, ahead) =
            self.last_and_ahead(seconds, seconds + PTS_MATCH_TOLERANCE_SECONDS)?;
        Ok((last.or(first), ahead))
    }

    /// Decodes every frame from the keyframe at or before `seconds` through the last frame at or before
    /// `seconds + PTS_MATCH_TOLERANCE_SECONDS` without skipping unreferenced pictures, invoking `on_frame` for each
    /// so hardware surfaces are consumed one at a time. Returns `(next_pts_seconds, reached_eof)`.
    pub fn decode_gop_through(
        &mut self,
        seconds: f64,
        on_frame: impl FnMut(DecodedFrame) -> Result<(), String>,
    ) -> Result<(Option<f64>, bool), DecodeError> {
        self.decode_gop_through_of(seconds, on_frame)
    }

    fn decode_gop_through_of<T: Taken>(
        &mut self,
        seconds: f64,
        mut on_frame: impl FnMut(T) -> Result<(), String>,
    ) -> Result<(Option<f64>, bool), DecodeError> {
        self.skip_before = None;
        let target = seconds + PTS_MATCH_TOLERANCE_SECONDS;
        let tb = self.info.time_base.as_f64();
        let mut back = 0.0;
        loop {
            let from = seconds - back;
            self.seek(from)?;
            let Some(first) = self.next_of::<T>()? else {
                return Ok((None, true));
            };
            if first.pts() as f64 * tb > target && from > self.start_seconds() {
                back = if back == 0.0 { 1.0 } else { back * 2.0 };
                continue;
            }
            if first.pts() as f64 * tb > target {
                on_frame(first).map_err(|e| plain_error("decode_gop", e))?;
                return Ok((None, false));
            }
            on_frame(first).map_err(|e| plain_error("decode_gop", e))?;
            while let Some(frame) = self.next_of::<T>()? {
                let pts_s = frame.pts() as f64 * tb;
                if pts_s <= target {
                    on_frame(frame).map_err(|e| plain_error("decode_gop", e))?;
                } else {
                    return Ok((Some(pts_s), false));
                }
            }
            return Ok((None, true));
        }
    }

    fn start_seconds(&self) -> f64 {
        // SAFETY: the stream belongs to the format context this value owns.
        let start =
            unsafe { (**(*self.format).streams.add(self.stream_index as usize)).start_time };
        if start == ff::AV_NOPTS_VALUE {
            0.0
        } else {
            start as f64 * self.info.time_base.as_f64()
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), DecodeError> {
        let tb = self.info.time_base;
        let ts = (seconds * tb.den as f64 / tb.num as f64).round() as i64;
        let skip_demux_seek = self.at_start && seconds <= self.start_seconds() + 1e-4;
        // SAFETY: contexts owned by self.
        unsafe {
            if !skip_demux_seek {
                let r = ff::av_seek_frame(
                    self.format,
                    self.stream_index,
                    ts,
                    ff::AVSEEK_FLAG_BACKWARD as i32,
                );
                if r < 0 {
                    return Err(av_error("av_seek_frame", r));
                }
                self.at_start = false;
            }
            ff::av_packet_unref(self.held);
            self.holding = Held::Nothing;
            if self.has_decoded {
                ff::avcodec_flush_buffers(self.codec);
                // a hardware decoder can still hand back a frame of the old position after the flush (VideoToolbox's HEVC,
                // measured: the frame after the one just returned, once the next seek had flushed): taken and dropped here
                while ff::avcodec_receive_frame(self.codec, self.frame) == 0 {
                    ff::av_frame_unref(self.frame);
                }
            }
        }
        self.draining = false;
        self.finished = false;
        Ok(())
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        LIVE_DECODERS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: each free function accepts a pointer to a null pointer and sets it to null.
        unsafe {
            ff::av_frame_free(&mut self.frame);
            ff::av_packet_free(&mut self.packet);
            ff::av_packet_free(&mut self.held);
            ff::avcodec_free_context(&mut self.codec);
            ff::avformat_close_input(&mut self.format);
        }
    }
}

/// An FFmpeg enum's value as the code `editor-types` keeps: bindgen makes C enums `u32` on macOS and `i32` with MSVC.
fn code<T: TryInto<u32>>(value: T) -> u32 {
    value.try_into().unwrap_or(u32::MAX)
}

fn primaries(v: ff::AVColorPrimaries::Type) -> Primaries {
    use ff::AVColorPrimaries as P;
    match v {
        P::AVCOL_PRI_BT709 => Primaries::Bt709,
        P::AVCOL_PRI_BT2020 => Primaries::Bt2020,
        P::AVCOL_PRI_SMPTE432 => Primaries::DisplayP3,
        P::AVCOL_PRI_UNSPECIFIED => Primaries::Unspecified,
        other => Primaries::Other(code(other)),
    }
}

fn transfer(v: ff::AVColorTransferCharacteristic::Type) -> Transfer {
    use ff::AVColorTransferCharacteristic as T;
    match v {
        T::AVCOL_TRC_BT709
        | T::AVCOL_TRC_SMPTE170M
        | T::AVCOL_TRC_BT2020_10
        | T::AVCOL_TRC_BT2020_12 => Transfer::Bt709,
        T::AVCOL_TRC_IEC61966_2_1 => Transfer::Srgb,
        T::AVCOL_TRC_SMPTE2084 => Transfer::Pq,
        T::AVCOL_TRC_ARIB_STD_B67 => Transfer::Hlg,
        T::AVCOL_TRC_LINEAR => Transfer::Linear,
        T::AVCOL_TRC_UNSPECIFIED => Transfer::Unspecified,
        other => Transfer::Other(code(other)),
    }
}

fn matrix(v: ff::AVColorSpace::Type) -> Matrix {
    use ff::AVColorSpace as M;
    match v {
        M::AVCOL_SPC_BT709 => Matrix::Bt709,
        M::AVCOL_SPC_BT470BG | M::AVCOL_SPC_SMPTE170M => Matrix::Bt601,
        M::AVCOL_SPC_BT2020_NCL => Matrix::Bt2020Ncl,
        M::AVCOL_SPC_UNSPECIFIED => Matrix::Unspecified,
        other => Matrix::Other(code(other)),
    }
}

fn range(v: ff::AVColorRange::Type) -> Range {
    use ff::AVColorRange as R;
    match v {
        R::AVCOL_RANGE_MPEG => Range::Limited,
        R::AVCOL_RANGE_JPEG => Range::Full,
        _ => Range::Unspecified,
    }
}

#[cfg(test)]
mod memory_planes_tests {
    use super::*;

    /// The planes as the first version of `memory_planes` wrote them, sample by sample: the oracle the row-wise
    /// version must match byte for byte.
    ///
    /// # Safety
    /// As `memory_planes`.
    unsafe fn sample_by_sample(
        frame: *const ff::AVFrame,
        info: &FrameInfo,
        mutation: u32,
    ) -> [Vec<u8>; 2] {
        let wide = info.format.bytes_per_sample() == 2;
        let bytes = if wide { 2 } else { 1 };
        let (w, h) = (info.width as usize, info.height as usize);
        let (cw, ch) = (
            w.div_ceil(2),
            info.format.chroma_height(info.height) as usize,
        );
        // SAFETY: the caller's frame, read within each plane's rows
        unsafe {
            let f = &*frame;
            let row = |plane: usize, y: usize, len: usize| {
                std::slice::from_raw_parts(f.data[plane].add(y * f.linesize[plane] as usize), len)
            };
            let shift = if mutation == 1 { 0 } else { 6 };
            let word = |b: &[u8], i: usize| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]);
            let planar = f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV420P
                || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUVJ420P
                || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV420P10LE
                || f.format == ff::AVPixelFormat::AV_PIX_FMT_YUV422P10LE;
            let mut luma = Vec::new();
            let mut chroma = Vec::new();
            for y in 0..h {
                let r = row(0, y, w * bytes);
                if planar && wide {
                    for x in 0..w {
                        luma.extend_from_slice(&(word(r, x) << shift).to_le_bytes());
                    }
                } else {
                    luma.extend_from_slice(r);
                }
            }
            let (cb, cr) = if mutation == 2 { (2, 1) } else { (1, 2) };
            for y in 0..ch {
                if planar {
                    let (u, v) = (row(cb, y, cw * bytes), row(cr, y, cw * bytes));
                    for x in 0..cw {
                        if wide {
                            chroma.extend_from_slice(&(word(u, x) << shift).to_le_bytes());
                            chroma.extend_from_slice(&(word(v, x) << shift).to_le_bytes());
                        } else {
                            chroma.push(u[x]);
                            chroma.push(v[x]);
                        }
                    }
                } else {
                    let r = row(1, y, cw * 2 * bytes);
                    if mutation == 2 {
                        for pair in r.chunks(2 * bytes) {
                            chroma.extend_from_slice(&pair[bytes..]);
                            chroma.extend_from_slice(&pair[..bytes]);
                        }
                    } else {
                        chroma.extend_from_slice(r);
                    }
                }
            }
            [luma, chroma]
        }
    }

    fn assert_every_frame_through_the_seek(fixture: &str, count: usize) {
        let clip = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures")
            .join(fixture);
        let mut sequential = SoftwareDecoder::open(&clip).expect("open the fixture");
        let tb = sequential.info().time_base.as_f64();
        let mut frames = Vec::new();
        while let Some(frame) = sequential.next_frame().expect("decode in order") {
            frames.push(frame);
        }
        assert_eq!(frames.len(), count);
        assert!(frames.windows(2).all(|w| w[0].info.pts < w[1].info.pts));
        let time = |k: usize| frames[k].info.pts as f64 * tb;

        let mut seeking = SoftwareDecoder::open(&clip).expect("open the fixture");
        let mut check = |seconds: f64, k: usize, ahead_k: Option<usize>| {
            let shown = seeking
                .frame_at(seconds)
                .expect("frame_at")
                .expect("a frame");
            assert_eq!(
                shown.info.pts, frames[k].info.pts,
                "{fixture}: frame {k} asked at {seconds} s"
            );
            assert!(
                shown.planes == frames[k].planes,
                "{fixture}: frame {k}'s picture at {seconds} s"
            );
            let (shown, ahead) = seeking.sample_and_ahead(seconds).expect("sample_and_ahead");
            let shown = shown.expect("a frame");
            assert_eq!(
                shown.info.pts, frames[k].info.pts,
                "{fixture}: frame {k} at {seconds} s"
            );
            assert!(
                shown.planes == frames[k].planes,
                "{fixture}: frame {k}'s picture at {seconds} s"
            );
            let next = ahead_k.map(|n| &frames[n]);
            assert_eq!(
                ahead.as_ref().map(|f| f.info.pts),
                next.map(|f| f.info.pts),
                "{fixture}: ahead of frame {k} at {seconds} s"
            );
            assert!(
                ahead.map(|f| f.planes) == next.map(|f| f.planes.clone()),
                "{fixture}: after {k}"
            );
        };
        for k in (0..count).map(|i| (i * 37) % count) {
            let ahead_k = (k + 1 < count).then_some(k + 1);
            check(time(k), k, ahead_k);
            let halfway = ahead_k.map_or(1.0 / 60.0, |n| (time(n) - time(k)) / 2.0);
            check(time(k) + halfway, k, ahead_k);
        }
        check(time(0) - 1.0, 0, None);
        check(time(count - 1) + 5.0, count - 1, None);
        check(time(0), 0, Some(1));
    }

    #[test]
    fn frame_at_lands_on_every_frame_of_a_stream_with_b_frames() {
        assert_every_frame_through_the_seek("testsrc2-256x144-30fps-bframes.mp4", 60);
    }

    #[test]
    fn a_seek_leaves_unreferenced_pictures_before_its_frame_undecoded() {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures");
        let mut with_b =
            SoftwareDecoder::open(&fixtures.join("testsrc2-256x144-30fps-bframes.mp4"))
                .expect("open the fixture");
        assert_eq!(
            with_b.0.unreferenced,
            Some(Unreferenced::H264 { length_size: 4 })
        );
        with_b
            .frame_at(11.0 / 30.0)
            .expect("frame_at")
            .expect("a frame");
        assert!(
            with_b.0.skipped > 0,
            "the B-pictures before frame 11 are skipped"
        );
        let skipped = with_b.0.skipped;
        while with_b.next_frame().expect("decode on").is_some() {}
        assert_eq!(with_b.0.skipped, skipped, "decoding on skips nothing");

        let mut all_referenced =
            SoftwareDecoder::open(&fixtures.join("testsrc2-256x144-30fps.mp4"))
                .expect("open the fixture");
        all_referenced
            .frame_at(9.0 / 30.0)
            .expect("frame_at")
            .expect("a frame");
        assert_eq!(all_referenced.0.skipped, 0);
    }

    #[test]
    fn frame_at_lands_on_every_frame_of_a_variable_frame_rate_stream() {
        assert_every_frame_through_the_seek("testsrc2-256x144-vfr.mp4", 60);
    }

    #[test]
    fn row_wise_planes_match_the_sample_by_sample_ones_for_every_layout_and_mutation() {
        use ff::AVPixelFormat as F;
        let layouts = [
            (F::AV_PIX_FMT_YUV420P, PixelFormat::Nv12),
            (F::AV_PIX_FMT_YUVJ420P, PixelFormat::Nv12),
            (F::AV_PIX_FMT_NV12, PixelFormat::Nv12),
            (F::AV_PIX_FMT_YUV420P10LE, PixelFormat::P010),
            (F::AV_PIX_FMT_P010LE, PixelFormat::P010),
            (F::AV_PIX_FMT_YUV422P10LE, PixelFormat::P210),
            (F::AV_PIX_FMT_P210LE, PixelFormat::P210),
        ];
        let (w, h) = (37u32, 11u32);
        for (av_format, format) in layouts {
            assert_eq!(software_format(av_format), Some(format));
            // SAFETY: a frame allocated, filled within its planes' rows and freed here
            unsafe {
                let mut frame = ff::av_frame_alloc();
                assert!(!frame.is_null());
                (*frame).format = av_format;
                (*frame).width = w as i32;
                (*frame).height = h as i32;
                assert!(ff::av_frame_get_buffer(frame, 0) >= 0);
                let mut seed = 0x9e37_79b9u32;
                for plane in 0..3 {
                    let data = (*frame).data[plane];
                    if data.is_null() {
                        continue;
                    }
                    let rows = if plane == 0 || format == PixelFormat::P210 {
                        h
                    } else {
                        h.div_ceil(2)
                    };
                    let len = (*frame).linesize[plane] as usize * rows as usize;
                    for byte in std::slice::from_raw_parts_mut(data, len) {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        *byte = (seed >> 24) as u8;
                    }
                }
                let info = FrameInfo {
                    pts: 0,
                    time_base: Rational { num: 1, den: 30 },
                    width: w,
                    height: h,
                    format,
                    color: ColorInfo {
                        primaries: Primaries::Bt709,
                        transfer: Transfer::Bt709,
                        matrix: Matrix::Bt709,
                        range: Range::Limited,
                    },
                };
                for mutation in 0..3 {
                    let ours = memory_planes(frame, &info, mutation);
                    let oracle = sample_by_sample(frame, &info, mutation);
                    assert!(
                        ours == oracle,
                        "{format:?} from {av_format}, mutation {mutation}: the planes differ"
                    );
                }
                ff::av_frame_free(&mut frame);
            }
        }
    }
}

#[cfg(test)]
mod library_decoder_tests {
    use super::*;

    /// `count` grey 64x64 frames encoded by libsvtav1, written as an IVF file.
    fn write_av1_ivf(path: &Path, count: i64) {
        let mut body = Vec::new();
        let mut packets = 0u32;
        // SAFETY: one encoder, frame and packet, each checked after allocation and freed at the end; the frame's
        // planes are written within their rows and each packet's bytes are copied out before it is unreferenced.
        unsafe {
            let codec = ff::avcodec_find_encoder_by_name(c"libsvtav1".as_ptr());
            assert!(!codec.is_null(), "no libsvtav1 in this FFmpeg");
            let mut context = ff::avcodec_alloc_context3(codec);
            let mut frame = ff::av_frame_alloc();
            let mut packet = ff::av_packet_alloc();
            assert!(!context.is_null() && !frame.is_null() && !packet.is_null());
            (*context).width = 64;
            (*context).height = 64;
            (*context).pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_YUV420P;
            (*context).time_base = ff::AVRational { num: 1, den: 30 };
            (*context).framerate = ff::AVRational { num: 30, den: 1 };
            for (name, value) in [(c"preset", c"12"), (c"svtav1-params", c"lp=1")] {
                assert!(
                    ff::av_opt_set((*context).priv_data, name.as_ptr(), value.as_ptr(), 0) >= 0
                );
            }
            assert_eq!(ff::avcodec_open2(context, codec, ptr::null_mut()), 0);
            (*frame).format = ff::AVPixelFormat::AV_PIX_FMT_YUV420P;
            (*frame).width = 64;
            (*frame).height = 64;
            assert!(ff::av_frame_get_buffer(frame, 0) >= 0);
            for i in 0..=count {
                let input = if i < count {
                    assert!(ff::av_frame_make_writable(frame) >= 0);
                    for (plane, rows) in [(0, 64), (1, 32), (2, 32)] {
                        let len = (*frame).linesize[plane] as usize * rows;
                        std::slice::from_raw_parts_mut((*frame).data[plane], len).fill(128);
                    }
                    (*frame).pts = i;
                    frame
                } else {
                    ptr::null_mut()
                };
                assert_eq!(ff::avcodec_send_frame(context, input), 0);
                while ff::avcodec_receive_packet(context, packet) == 0 {
                    let data = std::slice::from_raw_parts((*packet).data, (*packet).size as usize);
                    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
                    body.extend_from_slice(&((*packet).pts as u64).to_le_bytes());
                    body.extend_from_slice(data);
                    packets += 1;
                    ff::av_packet_unref(packet);
                }
            }
            ff::av_packet_free(&mut packet);
            ff::av_frame_free(&mut frame);
            ff::avcodec_free_context(&mut context);
        }
        let mut ivf = b"DKIF".to_vec();
        ivf.extend_from_slice(&0u16.to_le_bytes());
        ivf.extend_from_slice(&32u16.to_le_bytes());
        ivf.extend_from_slice(b"AV01");
        ivf.extend_from_slice(&64u16.to_le_bytes());
        ivf.extend_from_slice(&64u16.to_le_bytes());
        ivf.extend_from_slice(&30u32.to_le_bytes());
        ivf.extend_from_slice(&1u32.to_le_bytes());
        ivf.extend_from_slice(&packets.to_le_bytes());
        ivf.extend_from_slice(&0u32.to_le_bytes());
        ivf.extend_from_slice(&body);
        std::fs::write(path, ivf).expect("write the IVF file");
    }

    #[test]
    fn av1_decodes_in_software_with_libdav1d_and_in_hardware_with_ffmpegs_own_decoder() {
        let dir = std::env::temp_dir().join(format!("editor-media-av1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let path = dir.join("grey-64.ivf");
        write_av1_ivf(&path, 3);

        assert_eq!(VideoDecoder::probe(&path).expect("probe").codec, "av1");
        // Every decoder holding the file is gone before the folder is removed: Windows will not delete an open file.
        {
            let mut software = SoftwareDecoder::open(&path).expect("open in software");
            assert_eq!(software.info().codec, "libdav1d");
            let frame = software.next_frame().expect("decode").expect("a frame");
            assert_eq!((frame.info.width, frame.info.height), (64, 64));
        }
        #[cfg(target_os = "macos")]
        {
            let hardware =
                VideoDecoder::open(&path, Backend::VideoToolbox).expect("open for VideoToolbox");
            assert_eq!(hardware.info().codec, "av1");
        }
        std::fs::remove_dir_all(&dir).expect("remove the scratch folder");
    }
}

#[cfg(test)]
mod unreferenced_tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn the_hardware_decoder_warms_up_on_its_embedded_clip_and_leaves_no_file() {
        prewarm_hardware_decoder().expect("the warm-up clip decodes");
        let path =
            std::env::temp_dir().join(format!("editor-decode-warmup-{}.mp4", std::process::id()));
        assert!(!path.exists());
        prewarm_hardware_decoder().expect("a second call is a no-op");
    }

    /// Length-prefixed NAL units, 4-byte sizes.
    fn packet(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter()
            .flat_map(|nal| {
                (nal.len() as u32)
                    .to_be_bytes()
                    .into_iter()
                    .chain(nal.iter().copied())
            })
            .collect()
    }

    fn hvcc(sps_byte2: Option<u8>) -> Vec<u8> {
        let mut record = vec![0u8; 22];
        record[0] = 1;
        record[21] = 0x03;
        // a VPS array, then the SPS array whose byte 2 holds sps_max_sub_layers_minus1
        record.push(u8::from(sps_byte2.is_some()) + 1);
        record.extend_from_slice(&[0x20, 0, 1, 0, 3, 0x40, 0x01, 0x0c]);
        if let Some(byte2) = sps_byte2 {
            record.extend_from_slice(&[0x21, 0, 1, 0, 4, 0x42, 0x01, byte2, 0x60]);
        }
        record
    }

    const TRAIL_N_TID1: [u8; 3] = [0x00, 0x02, 0xaf];
    const TRAIL_N_TID2: [u8; 3] = [0x00, 0x03, 0xaf];
    const TRAIL_N_TID0: [u8; 3] = [0x00, 0x01, 0xaf];
    const TRAIL_R_TID0: [u8; 3] = [0x02, 0x01, 0xaf];
    const PREFIX_SEI: [u8; 3] = [0x4e, 0x01, 0x05];
    const PPS: [u8; 3] = [0x44, 0x01, 0xc1];

    #[test]
    fn the_hevc_layout_comes_from_the_hvcc_sps() {
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &hvcc(Some(0x03))),
            Some(Unreferenced::Hevc {
                length_size: 4,
                top_layer: 1
            })
        );
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &hvcc(None)),
            None
        );
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &[0, 0, 0, 1, 0x40, 0x01]),
            None,
            "Annex B extradata is not parsed"
        );
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_H264, &[1, 0x64, 0, 0x1f, 0xfd]),
            Some(Unreferenced::H264 { length_size: 2 })
        );
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_VP9, &[1, 2, 3]),
            None
        );
    }

    #[test]
    fn the_hvcc_temporal_layer_count_raises_the_top_sub_layer_over_a_short_sps() {
        // The SPS declares one sub-layer, the record three: a TRAIL_N at TemporalId 1 is predicted from by TemporalId 2,
        // which in this non-dyadic order comes only after it.
        let mut record = hvcc(Some(0x01));
        record[21] = (3 << 3) | 0x03;
        let layout = Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &record).expect("hevc");
        assert_eq!(
            layout,
            Unreferenced::Hevc {
                length_size: 4,
                top_layer: 2
            }
        );
        let mut highest = 0;
        assert!(!layout.marks(&packet(&[&TRAIL_R_TID0]), &mut highest));
        assert!(
            !layout.marks(&packet(&[&TRAIL_N_TID1]), &mut highest),
            "a TemporalId 1 picture is not left undecoded before TemporalId 2 shows"
        );
        assert!(layout.marks(&packet(&[&TRAIL_N_TID2]), &mut highest));
        assert!(!layout.marks(&packet(&[&TRAIL_N_TID1]), &mut highest));
        // An unknown count (0) leaves the SPS's.
        record[21] = 0x03;
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &record),
            Some(Unreferenced::Hevc {
                length_size: 4,
                top_layer: 0
            })
        );
    }

    #[test]
    fn hevc_sub_layer_non_reference_pictures_at_the_top_sub_layer_are_unreferenced() {
        let top0 = Unreferenced::Hevc {
            length_size: 4,
            top_layer: 0,
        };
        let top1 = Unreferenced::Hevc {
            length_size: 4,
            top_layer: 1,
        };
        // a stream whose SPS declares one sub-layer but whose TRAIL_N pictures carry TemporalId 1, as some cameras write
        assert!(top0.marks(&packet(&[&TRAIL_N_TID1, &TRAIL_N_TID1]), &mut 0));
        assert!(top0.marks(&packet(&[&PREFIX_SEI, &TRAIL_N_TID0]), &mut 0));
        assert!(
            !top1.marks(&packet(&[&TRAIL_N_TID0]), &mut 0),
            "a higher sub-layer may predict from it"
        );
        assert!(!top0.marks(&packet(&[&TRAIL_R_TID0]), &mut 0));
        assert!(!top0.marks(&packet(&[&TRAIL_N_TID1, &TRAIL_R_TID0]), &mut 0));
        assert!(
            !top0.marks(&packet(&[&PPS, &TRAIL_N_TID1]), &mut 0),
            "a parameter set is never dropped"
        );
        assert!(!top0.marks(&packet(&[&PREFIX_SEI]), &mut 0), "no picture");
        assert!(
            !top0.marks(&packet(&[&[0x01, 0x0a, 0xaf]]), &mut 0),
            "another layer"
        );
        let mut cut = packet(&[&TRAIL_N_TID1]);
        cut.pop();
        assert!(!top0.marks(&cut, &mut 0), "a truncated unit");
        assert!(!top0.marks(&[], &mut 0));
    }

    #[test]
    fn a_sub_layer_non_reference_picture_below_the_highest_temporal_id_read_is_not_unreferenced() {
        let layout = Unreferenced::Hevc {
            length_size: 4,
            top_layer: 0,
        };
        let mut highest = 0;
        assert!(layout.marks(&packet(&[&TRAIL_N_TID1]), &mut highest));
        assert_eq!(highest, 1);
        assert!(!layout.marks(&packet(&[&TRAIL_R_TID0]), &mut highest));
        assert!(layout.marks(&packet(&[&TRAIL_N_TID2]), &mut highest));
        assert_eq!(highest, 2);
        assert!(
            !layout.marks(&packet(&[&TRAIL_N_TID1]), &mut highest),
            "a TemporalId 2 picture may predict from it"
        );
        assert!(!layout.marks(&packet(&[&PPS, &TRAIL_N_TID2]), &mut highest));
        assert_eq!(highest, 2);
    }

    #[test]
    fn h264_pictures_whose_slices_have_nal_ref_idc_0_are_unreferenced() {
        let layout = Unreferenced::H264 { length_size: 4 };
        assert!(layout.marks(&packet(&[&[0x01, 0x9a], &[0x01, 0x9b]]), &mut 0));
        assert!(layout.marks(
            &packet(&[&[0x09, 0x10], &[0x06, 0x05], &[0x01, 0x9a]]),
            &mut 0
        ));
        assert!(
            !layout.marks(&packet(&[&[0x21, 0x9a]]), &mut 0),
            "a reference P slice"
        );
        assert!(
            !layout.marks(&packet(&[&[0x65, 0x88]]), &mut 0),
            "an IDR slice"
        );
        assert!(
            !layout.marks(&packet(&[&[0x67, 0x64], &[0x01, 0x9a]]), &mut 0),
            "an SPS"
        );
        assert!(
            !layout.marks(&packet(&[&[0x06, 0x05]]), &mut 0),
            "no picture"
        );
    }

    #[test]
    fn vps_max_sub_layers_raises_top_layer_over_an_under_declared_sps() {
        let mut record = vec![0u8; 22];
        record[0] = 1;
        record[21] = 0x03; // numTemporalLayers = 0 (unknown), 4-byte lengths
        record.push(2); // VPS + SPS
        // VPS (kind 32, 4 bytes): byte 3 has vps_max_sub_layers_minus1 = 2 ((2 << 1) | 1 = 0x05)
        record.extend_from_slice(&[0x20, 0, 1, 0, 4, 0x40, 0x01, 0x0c, 0x05]);
        // SPS (kind 33, 4 bytes): byte 2 under-declares sps_max_sub_layers_minus1 = 0 (0x01)
        record.extend_from_slice(&[0x21, 0, 1, 0, 4, 0x42, 0x01, 0x01, 0x60]);
        assert_eq!(
            Unreferenced::of(ff::AVCodecID::AV_CODEC_ID_HEVC, &record),
            Some(Unreferenced::Hevc {
                length_size: 4,
                top_layer: 2
            })
        );
    }

    #[test]
    fn next_packet_revealing_a_higher_temporal_layer_keeps_held_and_later_lower_layer_pictures() {
        // Under-declared SPS (top_layer = 0) carrying TemporalId 1 and TemporalId 2 pictures.
        let layout = Some(Unreferenced::Hevc {
            length_size: 4,
            top_layer: 0,
        });
        let tb = 1.0 / 30.0;
        let target = Some(20.0 / 30.0);

        // Case 1 (`Held::Next` path): a held TRAIL_N at TID 1 (pts 10) is followed by a TID 2 packet
        // past the target (pts 25) or earlier in presentation order (pts 8): the packet becomes Held::Next
        // and MUST raise `highest_temporal` to 2 so a subsequent TID 1 picture (pts 12) is not skipped.
        let mut highest = 0;
        let step1 = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Nothing,
            0,
            10,
            &packet(&[&TRAIL_N_TID1]),
        );
        assert_eq!(step1, FeedStep::HoldPacket { temporal: 1 });
        assert_eq!(highest, 1);

        let step2 = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Unreferenced { temporal: 1 },
            10,
            25,
            &packet(&[&TRAIL_N_TID2]),
        );
        assert_eq!(
            step2,
            FeedStep::SendHeldAndQueueNext,
            "packet past target sends held and queues itself as Held::Next"
        );
        assert_eq!(
            highest, 2,
            "the Held::Next packet must raise highest_temporal to 2"
        );

        let step3 = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Nothing,
            0,
            12,
            &packet(&[&TRAIL_N_TID1]),
        );
        assert_eq!(
            step3,
            FeedStep::SendPacket,
            "after Held::Next revealed TemporalId 2, a later TemporalId 1 picture is not skipped"
        );

        // Case 2 (under-declared drop path): held TRAIL_N at TID 1 (pts 10) is followed by TID 2 (pts 15 <= target).
        // Because TID 2 may predict from TID 1, inspecting `next` first raises `highest_temporal` to 2 and
        // MUST keep `held` (SendHeldAndQueueNext) rather than dropping it.
        let mut highest = 0;
        let hold = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Nothing,
            0,
            10,
            &packet(&[&TRAIL_N_TID1]),
        );
        assert_eq!(hold, FeedStep::HoldPacket { temporal: 1 });
        let decide = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Unreferenced { temporal: 1 },
            10,
            15,
            &packet(&[&TRAIL_N_TID2]),
        );
        assert_eq!(
            decide,
            FeedStep::SendHeldAndQueueNext,
            "a later packet at TemporalId 2 must not drop the held TemporalId 1 picture"
        );
        assert_eq!(highest, 2);

        // Case 3 (same-layer drop path still skips): held TRAIL_N at TID 2 (pts 10) followed by TID 2 (pts 15 <= target)
        // drops held and holds the new TID 2 packet.
        let hold_top = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Nothing,
            0,
            10,
            &packet(&[&TRAIL_N_TID2]),
        );
        assert_eq!(hold_top, FeedStep::HoldPacket { temporal: 2 });
        let drop_top = decide_feed_step(
            layout,
            &mut highest,
            target,
            tb,
            Held::Unreferenced { temporal: 2 },
            10,
            15,
            &packet(&[&TRAIL_N_TID2]),
        );
        assert_eq!(drop_top, FeedStep::DropHeldAndHoldPacket { temporal: 2 });
    }

    #[test]
    fn decode_gop_through_yields_every_frame_in_bframe_gop_matching_sequential() {
        let clip = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps-bframes.mp4");
        let mut seq = SoftwareDecoder::open(&clip).expect("open sequential");
        let tb = seq.info().time_base.as_f64();
        let mut reference = Vec::new();
        while let Some(frame) = seq.next_frame().expect("next") {
            reference.push(frame);
        }
        let target_idx = 35;
        let target_s = reference[target_idx].info.pts as f64 * tb;

        let mut gop_dec = SoftwareDecoder::open(&clip).expect("open gop");
        let mut decoded = Vec::new();
        let (next_pts, eof) = gop_dec
            .decode_gop_through(target_s, |frame| {
                decoded.push(frame);
                Ok(())
            })
            .expect("decode_gop_through");
        assert!(!eof);
        assert_eq!(gop_dec.0.skipped, 0, "GOP decode must not skip B-frames");
        assert!(
            decoded.len() > 1,
            "decoded full GOP prefix up to frame {target_idx}, got {}",
            decoded.len()
        );
        let first_idx = reference
            .iter()
            .position(|f| f.info.pts == decoded[0].info.pts)
            .expect("first frame in reference");
        assert_eq!(first_idx + decoded.len() - 1, target_idx);
        for (offset, frame) in decoded.iter().enumerate() {
            let expected = &reference[first_idx + offset];
            assert_eq!(frame.info.pts, expected.info.pts);
            assert!(frame.planes == expected.planes);
        }
        let expected_next = reference[target_idx + 1].info.pts as f64 * tb;
        assert!((next_pts.expect("next pts") - expected_next).abs() < 1e-6);
    }
}
