//! Video decode with FFmpeg and the platform's hardware decoder.
//!
//! A [`VideoDecoder`] opens one file's best video stream and gives [`DecodedFrame`]s. With [`Backend::VideoToolbox`]
//! each frame stays in the decoder's own `CVPixelBuffer` (IOSurface-backed), owned by the [`HwSurface`] that holds the
//! FFmpeg frame: the GPU side imports that buffer (Gate A2) and keeps the surface alive until the GPU has finished
//! reading it. When the hardware decoder is asked for and FFmpeg does not offer it, decoding fails: a
//! [`VideoDecoder`] never falls back to software by itself (plan 4.1, "never a hidden CPU round trip").
//!
//! The fallback is a decoder of its own, [`SoftwareDecoder`], whose frames are [`MemoryFrame`]s (planes in memory, in
//! the layout a hardware frame's planes have), a type the GPU's import of a hardware surface does not take: whoever
//! opens one says so by name and uploads its frames (`editor_engine::source` holds the one opening policy).

use editor_ffmpeg_sys as ff;
use editor_types::{
    ColorInfo, FrameInfo, Matrix, PixelFormat, Primaries, Range, Rational, Transfer,
};
use std::ffi::{CStr, CString, c_void};
use std::fmt;
use std::path::Path;
use std::ptr;

/// Frames a caller may hold at once besides the decoder's own references, decoded and not yet imported: the decode
/// ahead queue's frames, the one its thread holds while the queue is full, and the one being imported
/// (`ahead::AHEAD` + 2, checked there). Windows' D3D11VA decodes into a pool of surfaces fixed when the decoder opens,
/// grown by this many; an imported frame no longer counts, since the importer gives its surface back once the copy is
/// recorded.
pub const HELD_OUTSIDE_THE_DECODER: usize = 8;

/// Which decoder a [`VideoDecoder`] uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Apple's VideoToolbox through FFmpeg's `videotoolbox` hwaccel; frames are `CVPixelBuffer`s.
    VideoToolbox,
    /// Direct3D 11 video decoding on the engine's D3D11 device (`editor_gpu::interop::d3d11::D3d11Bridge`, on the
    /// engine's adapter), Windows' primary decode (plan §15.5): frames are `ID3D11Texture2D` array slices, which the
    /// bridge copies on the GPU into textures shared with wgpu. Clone it for each decoder to open.
    #[cfg(windows)]
    D3d11(D3d11Device),
}

/// The engine's D3D11 device for a decoder or an encoder, holding one COM reference: a clone takes another, a drop gives
/// its own back, and the decoder or encoder it opens takes it. Many decoders open from clones of one.
#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
pub struct D3d11Device(ptr::NonNull<c_void>);

/// The head of every COM object's table of functions (`IUnknown`'s): how a reference is taken and given back.
#[cfg(windows)]
#[repr(C)]
struct ComTable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[cfg(windows)]
impl D3d11Device {
    /// The device `raw` points at, taking the reference it carries: `raw` is a D3D11 device pointer with one reference
    /// of its own, as each call of the importer's `decoder_device` gives.
    pub fn take(raw: *mut c_void) -> Self {
        Self(ptr::NonNull::new(raw).expect("a D3D11 device pointer"))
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
        // FFmpeg fills the rest at init (the immediate context, the video device and context, its lock)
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

/// What the stream says about itself before any frame is decoded.
#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub time_base: Rational,
    /// The stream's average frame rate, when the container gives one.
    pub frame_rate: Option<Rational>,
    pub duration_seconds: Option<f64>,
}

/// A decoded frame: what it is, and the surface that holds its pixels.
pub struct DecodedFrame {
    pub info: FrameInfo,
    pub surface: HwSurface,
}

/// One decoded hardware frame, owned: the FFmpeg frame and, through it, the platform surface. Dropping it gives the
/// surface back to the decoder's pool, so whoever reads the surface on the GPU keeps this alive until that read has
/// completed.
pub struct HwSurface {
    frame: *mut ff::AVFrame,
}

// SAFETY: the AVFrame is owned by this value alone (a reference of its own, made by av_frame_move_ref), and
// CVPixelBuffers may be used and released from any thread.
unsafe impl Send for HwSurface {}
unsafe impl Sync for HwSurface {}

impl HwSurface {
    /// The frame's `CVPixelBufferRef` (FFmpeg keeps it in `data[3]` for `AV_PIX_FMT_VIDEOTOOLBOX`). Valid while
    /// `self` lives; the caller retains it if it needs it longer.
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
    /// The frame's two planes copied to the CPU by FFmpeg (`av_hwframe_transfer_data`): rows of the picture's width
    /// without padding, luma then interleaved CbCr, 1 byte a sample (NV12) or 2 (P010, little-endian words). For checks:
    /// the copy goes through FFmpeg's own path, not the GPU import being checked.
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

/// A frame the software decoder decoded, in memory: its two planes in the layout a hardware frame's have
/// ([`HwSurface::read_planes`]): rows of the picture's width without padding, luma then interleaved CbCr, 1 byte a sample
/// (NV12) or 2 (P010: little-endian words, the 10-bit code in the high bits).
pub struct MemoryFrame {
    pub info: FrameInfo,
    pub planes: [Vec<u8>; 2],
}

/// What a decoder hands out for its current frame: a hardware frame ([`DecodedFrame`]) or one in memory
/// ([`MemoryFrame`]); the seek and the sample rules are the same for both.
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

/// `src`'s little-endian words moved left by `shift` bits into `out`.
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

/// A row of Cb words and a row of Cr words, interleaved CbCr into `out`, each moved left by `shift` bits.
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

/// A row of Cb bytes and a row of Cr bytes, interleaved CbCr into `out`.
fn interleave_bytes(out: &mut [u8], cb: &[u8], cr: &[u8]) {
    for ((o, &b), &r) in out.as_chunks_mut::<2>().0.iter_mut().zip(cb).zip(cr) {
        *o = [b, r];
    }
}

/// An interleaved CbCr row into `out` with the two samples (`size` bytes each) of every pair swapped.
fn swap_pairs(out: &mut [u8], src: &[u8], size: usize) {
    for (o, pair) in out
        .chunks_exact_mut(2 * size)
        .zip(src.chunks_exact(2 * size))
    {
        o[..size].copy_from_slice(&pair[size..]);
        o[size..].copy_from_slice(&pair[..size]);
    }
}

/// The layouts the software decoder's frames come in that v2 reads, as the hardware layout they become.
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

/// What a search for a time finds: the last frame at or before it, the first frame when there is none, the frame read
/// past it.
type Found<T> = (Option<T>, Option<T>, Option<T>);

/// One file's best video stream, decoded in presentation order.
pub struct VideoDecoder {
    format: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    packet: *mut ff::AVPacket,
    frame: *mut ff::AVFrame,
    stream_index: i32,
    info: StreamInfo,
    draining: bool,
    finished: bool,
    /// Decoding in software (a [`SoftwareDecoder`]'s), and its check mutation.
    software: bool,
    mutation: u32,
}

// SAFETY: the FFmpeg contexts are owned by this value and used from one thread at a time (&mut self).
unsafe impl Send for VideoDecoder {}

/// The decoders open in this process (M2's lifecycle check: a closed project leaves none).
static LIVE_DECODERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many decoders are open in this process (hardware and software).
pub fn live_decoders() -> usize {
    LIVE_DECODERS.load(std::sync::atomic::Ordering::Relaxed)
}

/// One file's best video stream decoded by FFmpeg's own software decoder, the fallback for a stream the hardware decoder
/// refuses: the same seek and sample rules as [`VideoDecoder`], its frames [`MemoryFrame`]s.
pub struct SoftwareDecoder(VideoDecoder);

impl SoftwareDecoder {
    /// Opens `path`'s best video stream in software, on as many threads as FFmpeg chooses.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        VideoDecoder::open_as(path, None).map(SoftwareDecoder)
    }

    /// The check mutations (`memory_planes`): 1 a 10-bit code left in the low bits, 2 Cb and Cr swapped.
    pub fn with_mutation(mut self, mutation: u32) -> Self {
        self.0.mutation = mutation;
        self
    }

    pub fn info(&self) -> &StreamInfo {
        &self.0.info
    }

    /// The next frame in presentation order, or `None` at the end of the stream.
    pub fn next_frame(&mut self) -> Result<Option<MemoryFrame>, DecodeError> {
        self.0.next_of()
    }

    /// [`VideoDecoder::frame_at`]'s rule.
    pub fn frame_at(&mut self, seconds: f64) -> Result<Option<MemoryFrame>, DecodeError> {
        let (last, first) = self.0.last_at_or_before(seconds, seconds + 5e-7)?;
        Ok(last.or(first))
    }

    /// [`VideoDecoder::sample_at`]'s rule.
    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<MemoryFrame>, DecodeError> {
        let (last, first) = self.0.last_at_or_before(seconds, seconds + 1e-4)?;
        Ok(last.or(first))
    }

    /// [`VideoDecoder::sample_and_ahead`]'s rule.
    pub fn sample_and_ahead(
        &mut self,
        seconds: f64,
    ) -> Result<(Option<MemoryFrame>, Option<MemoryFrame>), DecodeError> {
        let (last, first, ahead) = self.0.last_and_ahead(seconds, seconds + 1e-4)?;
        Ok((last.or(first), ahead))
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), DecodeError> {
        self.0.seek(seconds)
    }

    pub fn set_skip_nonkey(&mut self, skip_nonkey: bool) {
        self.0.set_skip_nonkey(skip_nonkey)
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
    // Not offered: decoding fails instead of falling back to software.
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

/// The loaded FFmpeg is the workspace's LGPL build, checked once per process before the first file is opened, so
/// every program that decodes inherits the check (plan section 11).
pub(crate) fn checked_build() -> Result<(), DecodeError> {
    static CHECK: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    CHECK
        .get_or_init(|| ff::check::verify_build().map(|_| ()))
        .clone()
        .map_err(|e| plain_error("ffmpeg", e))
}

impl VideoDecoder {
    /// The file's best video stream described without a decoder (no device, no hardware): its codec, size, time base,
    /// frame rate and duration.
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
                        CStr::from_ptr((*codec).name).to_string_lossy().into_owned()
                    },
                    width: (*params).width as u32,
                    height: (*params).height as u32,
                    time_base: Rational::new(tb.num as i64, tb.den as i64)
                        .ok_or_else(|| plain_error("probe", "zero time base"))?,
                    frame_rate: Rational::new(rate.num as i64, rate.den as i64)
                        .filter(|r| r.num > 0),
                    duration_seconds: duration,
                })
            })();
            ff::avformat_close_input(&mut format);
            described
        }
    }

    pub fn open(path: &Path, backend: Backend) -> Result<Self, DecodeError> {
        Self::open_as(path, Some(backend))
    }

    /// Opens `path` with the hardware `backend`, or in software (`None`, a [`SoftwareDecoder`]'s).
    fn open_as(path: &Path, backend: Option<Backend>) -> Result<Self, DecodeError> {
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
            },
            draining: false,
            finished: false,
            software: backend.is_none(),
            mutation: 0,
        };
        // counted from here: every path out of this function drops it (and uncounts it) or returns it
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
            let r = ff::avformat_find_stream_info(decoder.format, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_find_stream_info", r));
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
            decoder.codec = ff::avcodec_alloc_context3(codec_ptr);
            if decoder.codec.is_null() {
                return Err(plain_error("avcodec_alloc_context3", "out of memory"));
            }
            let r = ff::avcodec_parameters_to_context(decoder.codec, params);
            if r < 0 {
                return Err(av_error("avcodec_parameters_to_context", r));
            }
            match backend {
                // FFmpeg's own decoder, its frames in memory, on as many threads as it chooses
                None => (*decoder.codec).thread_count = 0,
                Some(Backend::VideoToolbox) => {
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
                    (*decoder.codec).hw_device_ctx = d3d11_device_context(shared)?;
                    (*decoder.codec).get_format = Some(pick_d3d11);
                    // D3D11VA decodes into a pool of surfaces fixed now: room for the frames a caller holds besides
                    // the decoder's own references
                    (*decoder.codec).extra_hw_frames = HELD_OUTSIDE_THE_DECODER as i32;
                }
            }
            (*decoder.codec).pkt_timebase = (*stream).time_base;
            let r = ff::avcodec_open2(decoder.codec, codec_ptr, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avcodec_open2", r));
            }
            decoder.packet = ff::av_packet_alloc();
            decoder.frame = ff::av_frame_alloc();
            if decoder.packet.is_null() || decoder.frame.is_null() {
                return Err(plain_error("av_packet_alloc", "out of memory"));
            }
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
            };
        }
        Ok(decoder)
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    /// The next frame in presentation order, or `None` at the end of the stream.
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
                    // EAGAIN after the flush packet: nothing more will come.
                    self.finished = true;
                    return Ok(None);
                }
                self.feed()?;
            }
        }
    }

    /// Reads packets until one of the video stream is sent, or sends the flush packet at the end of the file.
    unsafe fn feed(&mut self) -> Result<(), DecodeError> {
        unsafe {
            loop {
                let r = ff::av_read_frame(self.format, self.packet);
                if r == ff::AVERROR_EOF {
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
                let ours = (*self.packet).stream_index == self.stream_index;
                let sent = if ours {
                    ff::avcodec_send_packet(self.codec, self.packet)
                } else {
                    0
                };
                ff::av_packet_unref(self.packet);
                if sent < 0 {
                    return Err(av_error("avcodec_send_packet", sent));
                }
                if ours {
                    return Ok(());
                }
            }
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
            // a `yuvj` layout is full range whatever the frame says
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

    /// The frame on screen at `seconds`: the last one whose time is at or before it (the first frame if `seconds` is
    /// before it). Seeks to the keyframe before, then decodes forward; exact to the frame, not to the keyframe.
    pub fn frame_at(&mut self, seconds: f64) -> Result<Option<DecodedFrame>, DecodeError> {
        // Half a microsecond of slack for time stamps that do not land exactly on the fraction.
        let (last, first) = self.last_at_or_before(seconds, seconds + 5e-7)?;
        Ok(last.or(first))
    }

    /// The frame 0.1.11's canvas path draws for the source time `seconds`: the last frame whose time is at or before
    /// `seconds` plus a tenth of a millisecond (its `VideoFrameExtractor` over mediabunny's sample stream); before the
    /// first frame the first frame, which the canvas path's fallback to the page's `<video>` element shows when the
    /// extractor has no sample there (measured half a second ahead, `v2/gates/m1-video`, "late-first").
    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<DecodedFrame>, DecodeError> {
        let (last, first) = self.last_at_or_before(seconds, seconds + 1e-4)?;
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

    /// When `skip_nonkey` is true, asks FFmpeg to discard non-reference/non-key frames for fast filmstrip seeks.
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

    /// [`Self::last_at_or_before`], with the frame read past `target` (the next frame shown after it), which a reader
    /// going forward keeps rather than decoding again.
    fn last_and_ahead<T: Taken>(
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

    /// [`Self::sample_at`], with the frame read past the time (the next frame shown after it, when the stream has one).
    pub fn sample_and_ahead(
        &mut self,
        seconds: f64,
    ) -> Result<(Option<DecodedFrame>, Option<DecodedFrame>), DecodeError> {
        let (last, first, ahead) = self.last_and_ahead(seconds, seconds + 1e-4)?;
        Ok((last.or(first), ahead))
    }

    /// The stream's start time in seconds (0 when the container does not say).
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

    /// Goes back to the keyframe at or before `seconds`; the frames after it come next (the caller drops the ones
    /// before the time it wants).
    pub fn seek(&mut self, seconds: f64) -> Result<(), DecodeError> {
        let tb = self.info.time_base;
        let ts = (seconds * tb.den as f64 / tb.num as f64).round() as i64;
        // SAFETY: contexts owned by self.
        unsafe {
            let r = ff::av_seek_frame(
                self.format,
                self.stream_index,
                ts,
                ff::AVSEEK_FLAG_BACKWARD as i32,
            );
            if r < 0 {
                return Err(av_error("av_seek_frame", r));
            }
            ff::avcodec_flush_buffers(self.codec);
            // a hardware decoder can still hand back a frame of the old position after the flush (VideoToolbox's HEVC,
            // measured: the frame after the one just returned, once the next seek had flushed): taken and dropped here
            while ff::avcodec_receive_frame(self.codec, self.frame) == 0 {
                ff::av_frame_unref(self.frame);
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

    /// Every frame of `fixture`, asked at its own time and halfway to the next, in an order that seeks backwards and
    /// forwards, is the picture a decode from the start gives there, with the next one ahead. A time before the first
    /// frame gives the first, with nothing ahead (the first is itself the frame past the time); a time past the last
    /// gives the last, with nothing ahead.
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

    /// In the B-frame fixture a keyframe's leading pictures come before it on screen and are dropped after a seek to
    /// it, so the seek for frame 23 lands on keyframe 24, whose picture comes after the time, and must go back a second.
    #[test]
    fn frame_at_lands_on_every_frame_of_a_stream_with_b_frames() {
        assert_every_frame_through_the_seek("testsrc2-256x144-30fps-bframes.mp4", 60);
    }

    /// The same at a variable frame rate: 20 frames at 30 fps, 20 at 60, 20 at 24, with B-frames and open GOPs.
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
        // an odd width and height, so the chroma rounds up, and rows padded past the picture by FFmpeg's alignment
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
