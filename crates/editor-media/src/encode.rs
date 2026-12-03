//! Video encode with FFmpeg and the platform's hardware encoder, into an MP4 (Master Plan v8, section 8).
//!
//! A [`VideoEncoder`] owns the encoder's own pool of hardware frames: [`VideoEncoder::surface`] hands out an empty
//! [`EncoderSurface`] (on macOS an IOSurface-backed `CVPixelBuffer` from VideoToolbox's pool; on Windows a P010 D3D11
//! texture on the engine's device, for NVENC), the GPU writes its planes, and [`VideoEncoder::send`] gives it back to
//! the encoder, which must only happen once the GPU has finished writing (the caller's fence). There is no software
//! fallback: if the hardware encoder cannot open, `create` fails.

use crate::decode::DecodeError as Error;
use editor_ffmpeg_sys as ff;
use editor_types::{ColorInfo, Matrix, Primaries, Range, Rational, Transfer};
use std::ffi::{CString, c_void};
use std::path::{Path, PathBuf};
use std::ptr;

fn err(op: &'static str, code: i32) -> Error {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: av_strerror writes at most buf.len() bytes, NUL-terminated.
    unsafe { ff::av_strerror(code, buf.as_mut_ptr(), buf.len()) };
    let message = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Error { op, code, message }
}

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

/// Hardware video codec for [`VideoEncoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EncodeCodec {
    #[default]
    HevcMain10,
    H264Nv12,
    ProRes422,
    ProRes422Hq,
}

impl EncodeCodec {
    /// Pixel format expected by this codec (`P010` for HEVC 10-bit, `Nv12` for H.264 8-bit, `P210` for ProRes).
    pub fn pixel_format(self) -> editor_types::PixelFormat {
        match self {
            Self::HevcMain10 => editor_types::PixelFormat::P010,
            Self::H264Nv12 => editor_types::PixelFormat::Nv12,
            Self::ProRes422 | Self::ProRes422Hq => editor_types::PixelFormat::P210,
        }
    }

    /// Standard container file extension for this codec (`mp4` or `mov`).
    pub fn container_extension(self) -> &'static str {
        match self {
            Self::HevcMain10 | Self::H264Nv12 => "mp4",
            Self::ProRes422 | Self::ProRes422Hq => "mov",
        }
    }
}

/// Audio codec muxed alongside video by [`VideoEncoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AudioEncodeCodec {
    #[default]
    Aac,
    PcmS16Le,
    PcmS24Le,
}

/// Audio encode settings (input to [`VideoEncoder::send_audio`] is always interleaved `f32` at `sample_rate`).
#[derive(Clone, Debug)]
pub struct AudioEncodeSettings {
    pub codec: AudioEncodeCodec,
    pub sample_rate: u32,
    pub channels: u16,
    pub bit_rate: i64,
}

/// Which hardware encoder a [`VideoEncoder`] uses (Gate A4 / M8b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeBackend {
    /// macOS: `hevc_videotoolbox`, `h264_videotoolbox`, or `prores_videotoolbox` via VideoToolbox IOSurface pool.
    VideoToolbox,
    /// Windows: `hevc_nvenc` or `h264_nvenc` on the engine's D3D11 device.
    #[cfg(windows)]
    Nvenc(crate::decode::D3d11Device),
}

/// What to encode.
#[derive(Clone, Debug)]
pub struct EncodeSettings {
    pub backend: EncodeBackend,
    pub codec: EncodeCodec,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub bit_rate: i64,
    pub color: ColorInfo,
    pub gop_size: Option<i32>,
    pub max_b_frames: Option<i32>,
    pub audio: Option<AudioEncodeSettings>,
}

/// An empty frame of the encoder's own pool, for the GPU to fill.
pub struct EncoderSurface {
    frame: *mut ff::AVFrame,
    sw_format: editor_types::PixelFormat,
}

// SAFETY: the AVFrame is owned by this value alone, and CVPixelBuffers may be used from any thread.
unsafe impl Send for EncoderSurface {}
unsafe impl Sync for EncoderSurface {}

impl EncoderSurface {
    /// The frame's `CVPixelBufferRef`, valid while `self` lives.
    #[cfg(target_os = "macos")]
    pub fn cv_pixel_buffer(&self) -> *mut c_void {
        // SAFETY: a VIDEOTOOLBOX frame from av_hwframe_get_buffer keeps its buffer in data[3].
        unsafe { (*self.frame).data[3] as *mut c_void }
    }

    /// The frame's two planes copied to the CPU by FFmpeg (`av_hwframe_transfer_data`).
    pub fn read_planes(&self, width: u32, height: u32) -> Result<[Vec<u8>; 2], Error> {
        let info = editor_types::FrameInfo {
            pts: 0,
            time_base: Rational { num: 1, den: 1 },
            width,
            height,
            format: self.sw_format,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
        };
        // SAFETY: the frame is this surface's own hardware frame, alive while `self` lives.
        unsafe { crate::decode::transfer_planes(self.frame, &info) }
    }
}

// SAFETY: the pool frame's handle, valid while the AVFrame (owned by self) lives: on macOS data[3], its
// CVPixelBufferRef; on Windows a pointer to data[0], the ID3D11Texture2D, followed by data[1], its array slice (the
// layout a decoded D3D11 frame's `raw` has).
unsafe impl editor_types::NativeSurface for EncoderSurface {
    fn raw(&self) -> *mut c_void {
        #[cfg(windows)]
        return unsafe { (*self.frame).data.as_ptr() as *mut c_void };
        #[cfg(not(windows))]
        unsafe {
            (*self.frame).data[3] as *mut c_void
        }
    }
}

impl Drop for EncoderSurface {
    fn drop(&mut self) {
        // SAFETY: allocated by av_frame_alloc, freed once.
        unsafe { ff::av_frame_free(&mut self.frame) };
    }
}

/// What a finished export wrote.
#[derive(Clone, Debug)]
pub struct EncodeSummary {
    pub path: PathBuf,
    pub frames: i64,
    pub packets: i64,
    pub audio_samples: i64,
    pub audio_packets: i64,
    pub bytes: u64,
}

struct AudioEncoderState {
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    swr: *mut ff::SwrContext,
    frame: *mut ff::AVFrame,
    channels: usize,
    frame_samples: usize,
    pending_f32: Vec<f32>,
    pts: i64,
}

pub struct VideoEncoder {
    output: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    frames_ctx: *mut ff::AVBufferRef,
    packet: *mut ff::AVPacket,
    audio: Option<AudioEncoderState>,
    sw_format: editor_types::PixelFormat,
    path: PathBuf,
    frames: i64,
    packets: i64,
    audio_samples: i64,
    audio_packets: i64,
    header_written: bool,
    /// The file exists (opened by this encoder); until `complete`, dropping the encoder removes it.
    opened: bool,
    /// `finish` wrote the trailer and closed the file.
    complete: bool,
}

// SAFETY: the FFmpeg contexts are owned by this value and used through &mut self.
unsafe impl Send for VideoEncoder {}

#[allow(
    clippy::unnecessary_cast,
    reason = "bindgen types these C enums as u32 with clang on macOS and as i32 with MSVC"
)]
fn color_fields(color: ColorInfo) -> (u32, u32, u32, u32) {
    use ff::{
        AVColorPrimaries as P, AVColorRange as R, AVColorSpace as M,
        AVColorTransferCharacteristic as T,
    };
    let primaries = match color.primaries {
        Primaries::Bt709 => P::AVCOL_PRI_BT709,
        Primaries::Bt2020 => P::AVCOL_PRI_BT2020,
        Primaries::DisplayP3 => P::AVCOL_PRI_SMPTE432,
        _ => P::AVCOL_PRI_UNSPECIFIED,
    };
    let transfer = match color.transfer {
        Transfer::Bt709 => T::AVCOL_TRC_BT709,
        Transfer::Srgb => T::AVCOL_TRC_IEC61966_2_1,
        Transfer::Pq => T::AVCOL_TRC_SMPTE2084,
        Transfer::Hlg => T::AVCOL_TRC_ARIB_STD_B67,
        Transfer::Linear => T::AVCOL_TRC_LINEAR,
        _ => T::AVCOL_TRC_UNSPECIFIED,
    };
    let matrix = match color.matrix {
        Matrix::Bt709 => M::AVCOL_SPC_BT709,
        Matrix::Bt601 => M::AVCOL_SPC_SMPTE170M,
        Matrix::Bt2020Ncl => M::AVCOL_SPC_BT2020_NCL,
        _ => M::AVCOL_SPC_UNSPECIFIED,
    };
    let range = match color.range {
        Range::Limited => R::AVCOL_RANGE_MPEG,
        Range::Full => R::AVCOL_RANGE_JPEG,
        Range::Unspecified => R::AVCOL_RANGE_UNSPECIFIED,
    };
    (
        primaries as u32,
        transfer as u32,
        matrix as u32,
        range as u32,
    )
}

impl VideoEncoder {
    /// Opens the backend's video encoder (plus optional muxed audio track) into an MP4 or MOV container at `path`.
    /// Refuses a path where a file already exists (overwriting is the caller's decision, made by removing it first).
    /// Until `finish` succeeds the file is partial: an error, a `cancel` or a drop removes it.
    pub fn create(path: &Path, settings: &EncodeSettings) -> Result<Self, Error> {
        if path.exists() {
            return Err(plain(
                "create",
                format!(
                    "a file already exists at {}: the encoder does not overwrite",
                    path.display()
                ),
            ));
        }
        crate::decode::checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain("create", "path has a NUL"))?;
        let sw_format = settings.codec.pixel_format();
        let is_prores = matches!(
            settings.codec,
            EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq
        );
        let mut enc = VideoEncoder {
            output: ptr::null_mut(),
            codec: ptr::null_mut(),
            stream: ptr::null_mut(),
            frames_ctx: ptr::null_mut(),
            packet: ptr::null_mut(),
            audio: None,
            sw_format,
            path: path.to_path_buf(),
            frames: 0,
            packets: 0,
            audio_samples: 0,
            audio_packets: 0,
            header_written: false,
            opened: false,
            complete: false,
        };
        let (primaries, transfer, matrix, range) = color_fields(settings.color);
        // SAFETY: the standard FFmpeg encode set-up; every pointer is checked and Drop frees what was made.
        unsafe {
            let fmt_name = if is_prores {
                c"mov".as_ptr()
            } else {
                ptr::null()
            };
            let r = ff::avformat_alloc_output_context2(
                &mut enc.output,
                ptr::null(),
                fmt_name,
                c_path.as_ptr(),
            );
            if r < 0 || enc.output.is_null() {
                return Err(err("avformat_alloc_output_context2", r));
            }
            let (encoder_name, hw_format) = match (&settings.backend, settings.codec) {
                (EncodeBackend::VideoToolbox, EncodeCodec::HevcMain10) => (
                    "hevc_videotoolbox",
                    ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
                ),
                (EncodeBackend::VideoToolbox, EncodeCodec::H264Nv12) => (
                    "h264_videotoolbox",
                    ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
                ),
                (
                    EncodeBackend::VideoToolbox,
                    EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq,
                ) => (
                    "prores_videotoolbox",
                    ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
                ),
                #[cfg(windows)]
                (EncodeBackend::Nvenc(_), EncodeCodec::HevcMain10) => {
                    ("hevc_nvenc", ff::AVPixelFormat::AV_PIX_FMT_D3D11)
                }
                #[cfg(windows)]
                (EncodeBackend::Nvenc(_), EncodeCodec::H264Nv12) => {
                    ("h264_nvenc", ff::AVPixelFormat::AV_PIX_FMT_D3D11)
                }
                #[cfg(windows)]
                (EncodeBackend::Nvenc(_), EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq) => {
                    return Err(plain(
                        "create",
                        "Apple ProRes hardware encode is only available on macOS",
                    ));
                }
            };
            let name = CString::new(encoder_name).unwrap();
            let codec = ff::avcodec_find_encoder_by_name(name.as_ptr());
            if codec.is_null() {
                return Err(plain(
                    "avcodec_find_encoder_by_name",
                    format!("{encoder_name} is not in this FFmpeg"),
                ));
            }
            enc.stream = ff::avformat_new_stream(enc.output, ptr::null());
            enc.codec = ff::avcodec_alloc_context3(codec);
            if enc.stream.is_null() || enc.codec.is_null() {
                return Err(plain("avcodec_alloc_context3", "out of memory"));
            }
            let mut device: *mut ff::AVBufferRef = ptr::null_mut();
            match &settings.backend {
                EncodeBackend::VideoToolbox => {
                    let r = ff::av_hwdevice_ctx_create(
                        &mut device,
                        ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                        ptr::null(),
                        ptr::null_mut(),
                        0,
                    );
                    if r < 0 {
                        return Err(err("av_hwdevice_ctx_create(videotoolbox)", r));
                    }
                }
                // the engine's device, so the GPU's frames reach the encoder without leaving the card
                #[cfg(windows)]
                EncodeBackend::Nvenc(shared) => {
                    device = crate::decode::d3d11_device_context(shared.clone())?
                }
            }
            enc.frames_ctx = ff::av_hwframe_ctx_alloc(device);
            ff::av_buffer_unref(&mut device);
            if enc.frames_ctx.is_null() {
                return Err(plain("av_hwframe_ctx_alloc", "out of memory"));
            }
            let frames = (*enc.frames_ctx).data as *mut ff::AVHWFramesContext;
            // on Windows, with no initial pool size, FFmpeg makes a texture of its own per frame as frames are asked for
            // (no fixed array to run dry, W5)
            let ff_sw_pix = match settings.codec {
                EncodeCodec::HevcMain10 => ff::AVPixelFormat::AV_PIX_FMT_P010LE,
                EncodeCodec::H264Nv12 => ff::AVPixelFormat::AV_PIX_FMT_NV12,
                EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq => {
                    ff::AVPixelFormat::AV_PIX_FMT_P210LE
                }
            };
            (*frames).format = hw_format;
            (*frames).sw_format = ff_sw_pix;
            (*frames).width = settings.width as i32;
            (*frames).height = settings.height as i32;
            let r = ff::av_hwframe_ctx_init(enc.frames_ctx);
            if r < 0 {
                return Err(err("av_hwframe_ctx_init", r));
            }
            let c = enc.codec;
            (*c).width = settings.width as i32;
            (*c).height = settings.height as i32;
            (*c).pix_fmt = hw_format;
            (*c).sw_pix_fmt = ff_sw_pix;
            (*c).hw_frames_ctx = ff::av_buffer_ref(enc.frames_ctx);
            (*c).time_base = ff::AVRational {
                num: settings.frame_rate.den as i32,
                den: settings.frame_rate.num as i32,
            };
            (*c).framerate = ff::AVRational {
                num: settings.frame_rate.num as i32,
                den: settings.frame_rate.den as i32,
            };
            (*c).bit_rate = if is_prores { 0 } else { settings.bit_rate };
            if let Some(gop) = settings.gop_size {
                (*c).gop_size = gop;
            }
            if let Some(b_frames) = settings.max_b_frames {
                (*c).max_b_frames = b_frames;
            }
            match settings.codec {
                EncodeCodec::HevcMain10 => {
                    (*c).profile = ff::AV_PROFILE_HEVC_MAIN_10 as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"hvc1");
                }
                EncodeCodec::H264Nv12 => {
                    (*c).profile = ff::AV_PROFILE_H264_HIGH as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"avc1");
                }
                EncodeCodec::ProRes422 => {
                    (*c).profile = ff::AV_PROFILE_PRORES_STANDARD as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"apcn");
                    if !(*c).priv_data.is_null() {
                        ff::av_opt_set(
                            (*c).priv_data,
                            c"profile".as_ptr(),
                            c"standard".as_ptr(),
                            0,
                        );
                    }
                }
                EncodeCodec::ProRes422Hq => {
                    (*c).profile = ff::AV_PROFILE_PRORES_HQ as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"apch");
                    if !(*c).priv_data.is_null() {
                        ff::av_opt_set((*c).priv_data, c"profile".as_ptr(), c"hq".as_ptr(), 0);
                    }
                }
            }
            (*c).color_primaries = primaries as _;
            (*c).color_trc = transfer as _;
            (*c).colorspace = matrix as _;
            (*c).color_range = range as _;
            if (*(*enc.output).oformat).flags & ff::AVFMT_GLOBALHEADER as i32 != 0 {
                (*c).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
            }
            let r = ff::avcodec_open2(c, codec, ptr::null_mut());
            if r < 0 {
                return Err(err("avcodec_open2", r));
            }
            let r = ff::avcodec_parameters_from_context((*enc.stream).codecpar, c);
            if r < 0 {
                return Err(err("avcodec_parameters_from_context", r));
            }
            (*enc.stream).time_base = (*c).time_base;
            (*enc.stream).avg_frame_rate = (*c).framerate;

            if let Some(ref audio) = settings.audio {
                enc.audio = Some(unsafe_open_audio_stream(enc.output, audio)?);
            }

            let r = ff::avio_open(
                &mut (*enc.output).pb,
                c_path.as_ptr(),
                ff::AVIO_FLAG_WRITE as i32,
            );
            if r < 0 {
                return Err(err("avio_open", r));
            }
            enc.opened = true;
            let mut mux_opts: *mut ff::AVDictionary = ptr::null_mut();
            if !is_prores {
                ff::av_dict_set(
                    &mut mux_opts,
                    c"movflags".as_ptr(),
                    c"+faststart".as_ptr(),
                    0,
                );
            }
            let r = ff::avformat_write_header(enc.output, &mut mux_opts);
            ff::av_dict_free(&mut mux_opts);
            if r < 0 {
                return Err(err("avformat_write_header", r));
            }
            enc.header_written = true;
            enc.packet = ff::av_packet_alloc();
            if enc.packet.is_null() {
                return Err(plain("av_packet_alloc", "out of memory"));
            }
        }
        Ok(enc)
    }

    /// An empty frame from the encoder's pool.
    pub fn surface(&mut self) -> Result<EncoderSurface, Error> {
        // SAFETY: a fresh frame filled by the frames context this encoder owns.
        unsafe {
            let frame = ff::av_frame_alloc();
            if frame.is_null() {
                return Err(plain("av_frame_alloc", "out of memory"));
            }
            let r = ff::av_hwframe_get_buffer(self.frames_ctx, frame, 0);
            if r < 0 {
                let mut f = frame;
                ff::av_frame_free(&mut f);
                return Err(err("av_hwframe_get_buffer", r));
            }
            Ok(EncoderSurface {
                frame,
                sw_format: self.sw_format,
            })
        }
    }

    /// Encodes `surface` as frame number `index` (its time is `index` frame durations). Call only once the GPU has
    /// finished writing it.
    pub fn send(&mut self, surface: EncoderSurface, index: i64) -> Result<(), Error> {
        // SAFETY: the frame came from this encoder's pool; send copies its reference.
        unsafe {
            let f = surface.frame;
            (*f).pts = index;
            (*f).color_primaries = (*self.codec).color_primaries;
            (*f).color_trc = (*self.codec).color_trc;
            (*f).colorspace = (*self.codec).colorspace;
            (*f).color_range = (*self.codec).color_range;
            let r = ff::avcodec_send_frame(self.codec, f);
            if r < 0 {
                return Err(err("avcodec_send_frame", r));
            }
        }
        self.frames += 1;
        drop(surface);
        self.drain()
    }

    fn drain(&mut self) -> Result<(), Error> {
        let mut count = 0i64;
        // SAFETY: receive/write loop on contexts this value owns.
        unsafe {
            drain_stream(
                self.output,
                self.codec,
                self.stream,
                self.packet,
                &mut count,
            )?
        };
        self.packets += count;
        Ok(())
    }

    /// Queues interleaved `f32` audio samples (`channels` floats per frame at the stream's sample rate) and muxes
    /// completed audio frames interleaved with video.
    pub fn send_audio(&mut self, interleaved_f32: &[f32]) -> Result<(), Error> {
        if interleaved_f32.is_empty() {
            return Ok(());
        }
        let Some(ref mut audio) = self.audio else {
            return Err(plain("send_audio", "encoder has no audio stream"));
        };
        if !interleaved_f32.len().is_multiple_of(audio.channels) {
            return Err(plain(
                "send_audio",
                format!(
                    "interleaved buffer length {} is not divisible by {} channels",
                    interleaved_f32.len(),
                    audio.channels
                ),
            ));
        }
        audio.pending_f32.extend_from_slice(interleaved_f32);
        let chunk_floats = audio.frame_samples * audio.channels;
        let mut packets = 0i64;
        while audio.pending_f32.len() >= chunk_floats {
            let n = audio.frame_samples;
            // SAFETY: `audio` contexts and `self.output` are valid while `self` lives.
            unsafe {
                encode_audio_chunk(
                    self.output,
                    self.packet,
                    audio,
                    n,
                    &mut self.audio_samples,
                    &mut packets,
                )?;
            }
        }
        self.audio_packets += packets;
        Ok(())
    }

    /// Flushes video and audio encoders, writes the trailer and closes the file.
    pub fn finish(mut self) -> Result<EncodeSummary, Error> {
        // SAFETY: the flush frame, then the trailer, on contexts this value owns.
        unsafe {
            let r = ff::avcodec_send_frame(self.codec, ptr::null());
            if r < 0 && r != ff::AVERROR_EOF {
                return Err(err("avcodec_send_frame(flush)", r));
            }
        }
        self.drain()?;

        if let Some(mut audio) = self.audio.take() {
            let rem_frames = audio.pending_f32.len() / audio.channels;
            let mut packets = 0i64;
            let res = (|| -> Result<(), Error> {
                if rem_frames > 0 {
                    // SAFETY: remaining buffered samples fit within `audio.frame_samples`.
                    unsafe {
                        encode_audio_chunk(
                            self.output,
                            self.packet,
                            &mut audio,
                            rem_frames,
                            &mut self.audio_samples,
                            &mut packets,
                        )?;
                    }
                }
                // SAFETY: flushing the audio encoder and draining remaining packets.
                unsafe {
                    let r = ff::avcodec_send_frame(audio.codec, ptr::null());
                    if r < 0 && r != ff::AVERROR_EOF {
                        return Err(err("avcodec_send_frame(audio flush)", r));
                    }
                    drain_stream(
                        self.output,
                        audio.codec,
                        audio.stream,
                        self.packet,
                        &mut packets,
                    )?;
                }
                Ok(())
            })();
            // Always free `audio` before checking `res` / returning so Drop can clean up cleanly.
            unsafe { free_audio_state(&mut audio) };
            self.audio_packets += packets;
            res?;
        }

        // SAFETY: header written in create; pb opened there.
        unsafe {
            let r = ff::av_write_trailer(self.output);
            if r < 0 {
                return Err(err("av_write_trailer", r));
            }
            ff::avio_closep(&mut (*self.output).pb);
        }
        self.header_written = false;
        self.complete = true;
        let bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        Ok(EncodeSummary {
            path: self.path.clone(),
            frames: self.frames,
            packets: self.packets,
            audio_samples: self.audio_samples,
            audio_packets: self.audio_packets,
            bytes,
        })
    }

    /// Stops without finishing: the partial file is removed (by `Drop`, as after an error).
    pub fn cancel(self) {
        drop(self);
    }
}

unsafe fn drain_stream(
    output: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    packet: *mut ff::AVPacket,
    packets: &mut i64,
) -> Result<(), Error> {
    unsafe {
        loop {
            let r = ff::avcodec_receive_packet(codec, packet);
            if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(err("avcodec_receive_packet", r));
            }
            ff::av_packet_rescale_ts(packet, (*codec).time_base, (*stream).time_base);
            (*packet).stream_index = (*stream).index;
            let r = ff::av_interleaved_write_frame(output, packet);
            if r < 0 {
                return Err(err("av_interleaved_write_frame", r));
            }
            *packets += 1;
        }
    }
}

unsafe fn unsafe_open_audio_stream(
    output: *mut ff::AVFormatContext,
    audio: &AudioEncodeSettings,
) -> Result<AudioEncoderState, Error> {
    if audio.sample_rate == 0 || audio.channels == 0 {
        return Err(plain(
            "create",
            "audio sample_rate and channels must be > 0",
        ));
    }
    let (enc_name, target_fmt, bit_rate) = match audio.codec {
        AudioEncodeCodec::Aac => (
            "aac",
            ff::AVSampleFormat::AV_SAMPLE_FMT_FLTP,
            audio.bit_rate.max(64_000),
        ),
        AudioEncodeCodec::PcmS16Le => ("pcm_s16le", ff::AVSampleFormat::AV_SAMPLE_FMT_S16, 0),
        AudioEncodeCodec::PcmS24Le => ("pcm_s24le", ff::AVSampleFormat::AV_SAMPLE_FMT_S32, 0),
    };
    let c_name = CString::new(enc_name).unwrap();
    unsafe {
        let a_codec = ff::avcodec_find_encoder_by_name(c_name.as_ptr());
        if a_codec.is_null() {
            return Err(plain(
                "avcodec_find_encoder_by_name",
                format!("{enc_name} is not in this FFmpeg"),
            ));
        }
        let stream = ff::avformat_new_stream(output, ptr::null());
        let mut codec = ff::avcodec_alloc_context3(a_codec);
        if stream.is_null() || codec.is_null() {
            if !codec.is_null() {
                ff::avcodec_free_context(&mut codec);
            }
            return Err(plain("avcodec_alloc_context3(audio)", "out of memory"));
        }
        (*codec).sample_fmt = target_fmt;
        (*codec).sample_rate = audio.sample_rate as i32;
        ff::av_channel_layout_default(&mut (*codec).ch_layout, audio.channels as i32);
        (*codec).bit_rate = bit_rate;
        (*codec).time_base = ff::AVRational {
            num: 1,
            den: audio.sample_rate as i32,
        };
        if (*(*output).oformat).flags & ff::AVFMT_GLOBALHEADER as i32 != 0 {
            (*codec).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        let r = ff::avcodec_open2(codec, a_codec, ptr::null_mut());
        if r < 0 {
            ff::avcodec_free_context(&mut codec);
            return Err(err("avcodec_open2(audio)", r));
        }
        let r = ff::avcodec_parameters_from_context((*stream).codecpar, codec);
        if r < 0 {
            ff::avcodec_free_context(&mut codec);
            return Err(err("avcodec_parameters_from_context(audio)", r));
        }
        (*stream).time_base = (*codec).time_base;

        let mut swr: *mut ff::SwrContext = ptr::null_mut();
        let r = ff::swr_alloc_set_opts2(
            &mut swr,
            &(*codec).ch_layout,
            (*codec).sample_fmt,
            (*codec).sample_rate,
            &(*codec).ch_layout,
            ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
            (*codec).sample_rate,
            0,
            ptr::null_mut(),
        );
        if r < 0 || swr.is_null() {
            if !swr.is_null() {
                ff::swr_free(&mut swr);
            }
            ff::avcodec_free_context(&mut codec);
            return Err(err("swr_alloc_set_opts2(audio)", r));
        }
        let r = ff::swr_init(swr);
        if r < 0 {
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(err("swr_init(audio)", r));
        }

        let frame_samples = if (*codec).frame_size > 0 {
            (*codec).frame_size as usize
        } else {
            1024
        };
        let mut frame = ff::av_frame_alloc();
        if frame.is_null() {
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(plain("av_frame_alloc(audio)", "out of memory"));
        }
        (*frame).format = (*codec).sample_fmt;
        (*frame).sample_rate = (*codec).sample_rate;
        (*frame).nb_samples = frame_samples as i32;
        ff::av_channel_layout_copy(&mut (*frame).ch_layout, &(*codec).ch_layout);
        let r = ff::av_frame_get_buffer(frame, 0);
        if r < 0 {
            ff::av_frame_free(&mut frame);
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(err("av_frame_get_buffer(audio)", r));
        }
        Ok(AudioEncoderState {
            codec,
            stream,
            swr,
            frame,
            channels: audio.channels as usize,
            frame_samples,
            pending_f32: Vec::with_capacity(frame_samples * audio.channels as usize * 2),
            pts: 0,
        })
    }
}

unsafe fn encode_audio_chunk(
    output: *mut ff::AVFormatContext,
    packet: *mut ff::AVPacket,
    audio: &mut AudioEncoderState,
    nb_samples: usize,
    total_samples: &mut i64,
    packets: &mut i64,
) -> Result<(), Error> {
    unsafe {
        let r = ff::av_frame_make_writable(audio.frame);
        if r < 0 {
            return Err(err("av_frame_make_writable(audio)", r));
        }
        (*audio.frame).nb_samples = nb_samples as i32;
        let in_ptr = audio.pending_f32.as_ptr() as *const u8;
        let converted = ff::swr_convert(
            audio.swr,
            (*audio.frame).extended_data,
            nb_samples as i32,
            &in_ptr,
            nb_samples as i32,
        );
        if converted < 0 {
            return Err(err("swr_convert(audio)", converted));
        }
        (*audio.frame).pts = audio.pts;
        audio.pts += nb_samples as i64;
        *total_samples += nb_samples as i64;
        let r = ff::avcodec_send_frame(audio.codec, audio.frame);
        if r < 0 {
            return Err(err("avcodec_send_frame(audio)", r));
        }
        drain_stream(output, audio.codec, audio.stream, packet, packets)?;
        audio.pending_f32.drain(..nb_samples * audio.channels);
        Ok(())
    }
}

unsafe fn free_audio_state(audio: &mut AudioEncoderState) {
    unsafe {
        ff::av_frame_free(&mut audio.frame);
        ff::swr_free(&mut audio.swr);
        ff::avcodec_free_context(&mut audio.codec);
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        // SAFETY: each free accepts null and nulls its pointer; the file is closed if still open.
        unsafe {
            if let Some(mut audio) = self.audio.take() {
                free_audio_state(&mut audio);
            }
            if !self.output.is_null() && !(*self.output).pb.is_null() {
                ff::avio_closep(&mut (*self.output).pb);
            }
            ff::av_packet_free(&mut self.packet);
            ff::avcodec_free_context(&mut self.codec);
            ff::av_buffer_unref(&mut self.frames_ctx);
            if !self.output.is_null() {
                ff::avformat_free_context(self.output);
                self.output = ptr::null_mut();
            }
        }
        // An unfinished file is not a video: an error, a cancel or a drop leaves nothing behind
        if self.opened && !self.complete {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_types::{Matrix, Primaries, Range, Transfer};

    fn settings() -> EncodeSettings {
        EncodeSettings {
            backend: EncodeBackend::VideoToolbox,
            codec: EncodeCodec::HevcMain10,
            width: 640,
            height: 360,
            frame_rate: Rational { num: 30, den: 1 },
            bit_rate: 2_000_000,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            gop_size: None,
            max_b_frames: None,
            audio: None,
        }
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let path =
            std::env::temp_dir().join(format!("editor-media-existing-{}.mp4", std::process::id()));
        std::fs::write(&path, b"keep me").unwrap();
        let refused = VideoEncoder::create(&path, &settings());
        assert!(refused.is_err(), "an existing file must be refused");
        assert_eq!(std::fs::read(&path).unwrap(), b"keep me");
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_unfinished_file_is_removed_when_the_encoder_goes() {
        let path = std::env::temp_dir().join(format!(
            "editor-media-unfinished-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let encoder =
            VideoEncoder::create(&path, &settings()).expect("hevc_videotoolbox on this Mac");
        assert!(path.exists(), "the header is written at create");
        drop(encoder);
        assert!(
            !path.exists(),
            "a dropped, unfinished encoder leaves no file"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn encodes_hevc_h264_and_prores_with_muxed_audio() {
        let cases = [
            (
                "hevc",
                EncodeCodec::HevcMain10,
                AudioEncodeCodec::Aac,
                "mp4",
                "hevc",
            ),
            (
                "h264",
                EncodeCodec::H264Nv12,
                AudioEncodeCodec::Aac,
                "mp4",
                "avc",
            ),
            (
                "prores422",
                EncodeCodec::ProRes422,
                AudioEncodeCodec::PcmS16Le,
                "mov",
                "prores",
            ),
            (
                "prores422hq",
                EncodeCodec::ProRes422Hq,
                AudioEncodeCodec::PcmS24Le,
                "mov",
                "prores",
            ),
        ];
        for (tag, vcodec, acodec, ext, expected_probe_codec) in cases {
            let path = std::env::temp_dir().join(format!(
                "editor-media-multicodec-{tag}-{}.{ext}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let mut s = settings();
            s.width = 320;
            s.height = 180;
            s.codec = vcodec;
            s.audio = Some(AudioEncodeSettings {
                codec: acodec,
                sample_rate: 48_000,
                channels: 2,
                bit_rate: 192_000,
            });
            let mut enc =
                VideoEncoder::create(&path, &s).unwrap_or_else(|e| panic!("create {tag}: {e:?}"));
            let total_frames = 15i64;
            let samples_per_frame = 48_000usize / 30;
            let mut audio_buf = vec![0.0f32; samples_per_frame * 2];
            for frame_idx in 0..total_frames {
                let surface = enc.surface().unwrap();
                enc.send(surface, frame_idx).unwrap();
                for i in 0..samples_per_frame {
                    let t = (frame_idx as usize * samples_per_frame + i) as f32 / 48_000.0;
                    let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25;
                    audio_buf[i * 2] = sample;
                    audio_buf[i * 2 + 1] = sample;
                }
                enc.send_audio(&audio_buf).unwrap();
            }
            let summary = enc.finish().unwrap();
            assert_eq!(summary.frames, total_frames);
            assert!(summary.bytes > 0, "{tag} produced empty file");

            let probed = crate::probe::probe_media(&path).unwrap();
            assert_eq!(probed.width, 320);
            assert_eq!(probed.height, 180);
            assert_eq!(
                probed.codec.as_deref(),
                Some(expected_probe_codec),
                "{tag} probe codec mismatch: {:?}",
                probed.codec
            );
            assert_eq!(probed.audio_channels, Some(2), "{tag} missing audio track");

            let mut vdec =
                crate::decode::VideoDecoder::open(&path, crate::decode::Backend::VideoToolbox)
                    .unwrap();
            let first = vdec.next_frame().unwrap().expect("decoded video frame");
            assert_eq!(first.info.width, 320);
            assert_eq!(first.info.format, vcodec.pixel_format(), "{tag} decode fmt");

            let mut adec = crate::audio::AudioDecoder::open(&path).unwrap();
            let mut pcm = vec![0.0f32; 4096 * 2];
            let got = adec.read_stereo_into(&mut pcm).unwrap();
            assert!(got > 0, "{tag} decoded zero audio samples");
            let max_abs = pcm[..got * 2]
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0f32, f32::max);
            assert!(max_abs > 0.05, "{tag} audio is silent: max_abs={max_abs}");

            let _ = std::fs::remove_file(&path);
        }
    }
}
