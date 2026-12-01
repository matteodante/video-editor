//! Audio decode (Gate C, audio): a file's best audio stream as `f32` samples, one `Vec` per channel, from an exact
//! sample for a given count, the window the mix asks for (`editor_core::audio::AudioClip::window`).
//!
//! The samples are converted as 0.1.11's decoder (mediabunny) converts PCM: 16-bit over 2^15, 32-bit (and 24-bit,
//! which FFmpeg hands over shifted into 32) over 2^31, floats as they are; each value exact in `f32`, so the two agree
//! to the bit. The stream is decoded from its start and the samples before the window skipped: the gate's sources are
//! seconds long (seeking within long files, and an encoder's priming such as AAC's, are for the audio milestone, M9).

use crate::decode::{DecodeError, av_error, checked_build, plain_error};
use editor_ffmpeg_sys as ff;
use std::ffi::CString;
use std::path::Path;
use std::ptr;

/// Decoded samples at the source's own rate.
#[derive(Clone, Debug, PartialEq)]
pub struct Pcm {
    pub rate: u32,
    /// One `Vec` per channel, in the stream's channel order.
    pub channels: Vec<Vec<f32>>,
}

/// The samples `start .. start + count` of `path`'s best audio stream (fewer when the stream ends first).
pub fn read_pcm(path: &Path, start: u64, count: usize) -> Result<Pcm, DecodeError> {
    checked_build()?;
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| plain_error("read_pcm", "path has a NUL"))?;
    // SAFETY: one format context, one codec context, one packet and one frame, each checked when made and freed on every
    // path below; the frame's planes are read only within its `nb_samples` and channel count.
    unsafe {
        let mut format: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 {
            return Err(av_error("avformat_open_input", r));
        }
        let mut codec_ctx: *mut ff::AVCodecContext = ptr::null_mut();
        let mut packet = ff::av_packet_alloc();
        let mut frame = ff::av_frame_alloc();
        let result = (|| {
            if packet.is_null() || frame.is_null() {
                return Err(plain_error("read_pcm", "out of memory"));
            }
            let r = ff::avformat_find_stream_info(format, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_find_stream_info", r));
            }
            let mut codec: *const ff::AVCodec = ptr::null();
            let index = ff::av_find_best_stream(
                format,
                ff::AVMediaType::AVMEDIA_TYPE_AUDIO,
                -1,
                -1,
                &mut codec,
                0,
            );
            if index < 0 {
                return Err(av_error("av_find_best_stream", index));
            }
            let stream = *(*format).streams.add(index as usize);
            codec_ctx = ff::avcodec_alloc_context3(codec);
            if codec_ctx.is_null() {
                return Err(plain_error("avcodec_alloc_context3", "out of memory"));
            }
            let r = ff::avcodec_parameters_to_context(codec_ctx, (*stream).codecpar);
            if r < 0 {
                return Err(av_error("avcodec_parameters_to_context", r));
            }
            let r = ff::avcodec_open2(codec_ctx, codec, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avcodec_open2", r));
            }
            let rate = (*codec_ctx).sample_rate as u32;
            let channel_count = (*codec_ctx).ch_layout.nb_channels.max(0) as usize;
            let mut pcm = Pcm {
                rate,
                channels: vec![Vec::with_capacity(count); channel_count],
            };
            let end = start + count as u64;
            let mut seen: u64 = 0;
            let mut draining = false;
            loop {
                if !draining {
                    let r = ff::av_read_frame(format, packet);
                    if r == ff::AVERROR_EOF {
                        draining = true;
                        let r = ff::avcodec_send_packet(codec_ctx, ptr::null());
                        if r < 0 {
                            return Err(av_error("avcodec_send_packet", r));
                        }
                    } else if r < 0 {
                        return Err(av_error("av_read_frame", r));
                    } else {
                        let ours = (*packet).stream_index == index;
                        let r = if ours {
                            ff::avcodec_send_packet(codec_ctx, packet)
                        } else {
                            0
                        };
                        ff::av_packet_unref(packet);
                        if r < 0 {
                            return Err(av_error("avcodec_send_packet", r));
                        }
                        if !ours {
                            continue;
                        }
                    }
                }
                loop {
                    let r = ff::avcodec_receive_frame(codec_ctx, frame);
                    if r == ff::averror(libc::EAGAIN) {
                        break;
                    }
                    if r == ff::AVERROR_EOF {
                        return Ok(pcm);
                    }
                    if r < 0 {
                        return Err(av_error("avcodec_receive_frame", r));
                    }
                    let n = (*frame).nb_samples.max(0) as u64;
                    let from = start.max(seen);
                    let to = end.min(seen + n);
                    if from < to {
                        append(
                            &mut pcm,
                            frame,
                            (from - seen) as usize,
                            (to - seen) as usize,
                        )?;
                    }
                    seen += n;
                    ff::av_frame_unref(frame);
                    if seen >= end {
                        return Ok(pcm);
                    }
                }
            }
        })();
        ff::av_frame_free(&mut frame);
        ff::av_packet_free(&mut packet);
        ff::avcodec_free_context(&mut codec_ctx);
        ff::avformat_close_input(&mut format);
        result
    }
}

/// Appends the samples `from .. to` of a decoded frame, converted to `f32`.
///
/// # Safety
/// `frame` is a decoded audio frame with at least `to` samples and `pcm.channels.len()` channels.
unsafe fn append(
    pcm: &mut Pcm,
    frame: *const ff::AVFrame,
    from: usize,
    to: usize,
) -> Result<(), DecodeError> {
    use ff::AVSampleFormat as F;
    let channels = pcm.channels.len();
    let format = unsafe { (*frame).format };
    let planar = matches!(
        format,
        F::AV_SAMPLE_FMT_U8P
            | F::AV_SAMPLE_FMT_S16P
            | F::AV_SAMPLE_FMT_S32P
            | F::AV_SAMPLE_FMT_FLTP
            | F::AV_SAMPLE_FMT_DBLP
    );
    let size = match format {
        F::AV_SAMPLE_FMT_U8 | F::AV_SAMPLE_FMT_U8P => 1,
        F::AV_SAMPLE_FMT_S16 | F::AV_SAMPLE_FMT_S16P => 2,
        F::AV_SAMPLE_FMT_S32
        | F::AV_SAMPLE_FMT_S32P
        | F::AV_SAMPLE_FMT_FLT
        | F::AV_SAMPLE_FMT_FLTP => 4,
        F::AV_SAMPLE_FMT_DBL | F::AV_SAMPLE_FMT_DBLP => 8,
        other => {
            return Err(plain_error(
                "read_pcm",
                format!("sample format {other}, which v2 does not read yet"),
            ));
        }
    };
    for (c, out) in pcm.channels.iter_mut().enumerate() {
        // SAFETY: the plane exists for every channel (planar) or once (interleaved), `to` samples long (the caller's
        // contract); each read stays inside it.
        let base = unsafe { *(*frame).extended_data.add(if planar { c } else { 0 }) };
        for i in from..to {
            let at = if planar { i } else { i * channels + c } * size;
            let p = unsafe { base.add(at) };
            let v = match format {
                F::AV_SAMPLE_FMT_U8 | F::AV_SAMPLE_FMT_U8P => {
                    ((unsafe { p.read() }) as f32 - 128.0) / 128.0
                }
                F::AV_SAMPLE_FMT_S16 | F::AV_SAMPLE_FMT_S16P => {
                    (unsafe { p.cast::<i16>().read_unaligned() }) as f32 / 32768.0
                }
                F::AV_SAMPLE_FMT_S32 | F::AV_SAMPLE_FMT_S32P => {
                    ((unsafe { p.cast::<i32>().read_unaligned() }) as f64 / 2_147_483_648.0) as f32
                }
                F::AV_SAMPLE_FMT_FLT | F::AV_SAMPLE_FMT_FLTP => unsafe {
                    p.cast::<f32>().read_unaligned()
                },
                _ => (unsafe { p.cast::<f64>().read_unaligned() }) as f32,
            };
            out.push(v);
        }
    }
    Ok(())
}

/// Output sample rate used by all real-time and resampled audio decoders in M9+.
pub const MIX_SAMPLE_RATE: u32 = 48_000;

/// Resampled waveform peak summary returned by [`extract_waveform_peaks`].
#[derive(Clone, Debug, PartialEq)]
pub struct WaveformPeaks {
    /// Absolute amplitude peaks in `0.0..=1.0`, one entry per `1 / samples_per_second` bucket.
    pub peaks: Vec<f32>,
    /// Stream duration in seconds.
    pub duration: f64,
    pub samples_per_second: u32,
}

/// Stateful seekable audio decoder that resamples any FFmpeg-supported audio stream to 48 kHz interleaved stereo
/// `f32` via `libswresample`.
pub struct AudioDecoder {
    format: *mut ff::AVFormatContext,
    codec_ctx: *mut ff::AVCodecContext,
    swr: *mut ff::SwrContext,
    packet: *mut ff::AVPacket,
    frame: *mut ff::AVFrame,
    stream_index: i32,
    stream_time_base: ff::AVRational,
    stream_start_pts: i64,
    source_rate: u32,
    source_channels: u16,
    duration_seconds: f64,
    eof: bool,
    draining: bool,
    /// Interleaved stereo `f32` samples produced by `swr`.
    pending: Vec<f32>,
    /// Next unread stereo sample-pair offset into `pending`.
    pending_start: usize,
    /// Global 48 kHz stereo sample-pair index of `pending[pending_start * 2..]`.
    next_out_sample: u64,
    /// When set after a seek, discard decoded samples until this 48 kHz stereo sample-pair index.
    seek_target_sample: Option<u64>,
    /// Scratch buffer for `swr_convert`.
    swr_scratch: Vec<f32>,
    container_seeks: u64,
}

// SAFETY: `AudioDecoder` exclusively owns its FFmpeg contexts and never aliases them across threads.
unsafe impl Send for AudioDecoder {}

impl AudioDecoder {
    /// Opens the best audio stream of `path` and prepares a 48 kHz stereo `f32` `SwrContext`.
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain_error("AudioDecoder::open", "path has a NUL"))?;
        // SAFETY: every allocated FFmpeg object is checked non-null and cleaned up on any early return or Drop.
        unsafe {
            let mut format: *mut ff::AVFormatContext = ptr::null_mut();
            let r =
                ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_open_input", r));
            }
            let mut codec_ctx: *mut ff::AVCodecContext = ptr::null_mut();
            let mut swr: *mut ff::SwrContext = ptr::null_mut();
            let mut packet = ff::av_packet_alloc();
            let mut frame = ff::av_frame_alloc();
            let init = (|| -> Result<Self, DecodeError> {
                if packet.is_null() || frame.is_null() {
                    return Err(plain_error("AudioDecoder::open", "out of memory"));
                }
                let r = ff::avformat_find_stream_info(format, ptr::null_mut());
                if r < 0 {
                    return Err(av_error("avformat_find_stream_info", r));
                }
                let mut codec: *const ff::AVCodec = ptr::null();
                let index = ff::av_find_best_stream(
                    format,
                    ff::AVMediaType::AVMEDIA_TYPE_AUDIO,
                    -1,
                    -1,
                    &mut codec,
                    0,
                );
                if index < 0 {
                    return Err(av_error("av_find_best_stream", index));
                }
                let stream = *(*format).streams.add(index as usize);
                codec_ctx = ff::avcodec_alloc_context3(codec);
                if codec_ctx.is_null() {
                    return Err(plain_error("avcodec_alloc_context3", "out of memory"));
                }
                let r = ff::avcodec_parameters_to_context(codec_ctx, (*stream).codecpar);
                if r < 0 {
                    return Err(av_error("avcodec_parameters_to_context", r));
                }
                let r = ff::avcodec_open2(codec_ctx, codec, ptr::null_mut());
                if r < 0 {
                    return Err(av_error("avcodec_open2", r));
                }
                let source_rate = ((*codec_ctx).sample_rate).max(1) as u32;
                let source_channels = ((*codec_ctx).ch_layout.nb_channels).clamp(1, 64) as u16;
                let mut in_layout: ff::AVChannelLayout = std::mem::zeroed();
                if (*codec_ctx).ch_layout.order == ff::AVChannelOrder::AV_CHANNEL_ORDER_UNSPEC {
                    ff::av_channel_layout_default(&mut in_layout, source_channels as i32);
                } else {
                    ff::av_channel_layout_copy(&mut in_layout, &(*codec_ctx).ch_layout);
                }
                let mut out_layout: ff::AVChannelLayout = std::mem::zeroed();
                ff::av_channel_layout_default(&mut out_layout, 2);
                let r = ff::swr_alloc_set_opts2(
                    &mut swr,
                    &out_layout,
                    ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                    MIX_SAMPLE_RATE as i32,
                    &in_layout,
                    (*codec_ctx).sample_fmt,
                    source_rate as i32,
                    0,
                    ptr::null_mut(),
                );
                ff::av_channel_layout_uninit(&mut in_layout);
                ff::av_channel_layout_uninit(&mut out_layout);
                if r < 0 || swr.is_null() {
                    return Err(av_error("swr_alloc_set_opts2", r));
                }
                let r = ff::swr_init(swr);
                if r < 0 {
                    return Err(av_error("swr_init", r));
                }
                let stream_time_base = (*stream).time_base;
                let stream_start_pts = if (*stream).start_time != ff::AV_NOPTS_VALUE {
                    (*stream).start_time
                } else {
                    0
                };
                let duration_seconds =
                    if (*stream).duration != ff::AV_NOPTS_VALUE && stream_time_base.den > 0 {
                        ((*stream).duration as f64)
                            * (stream_time_base.num as f64 / stream_time_base.den as f64)
                    } else if (*format).duration != ff::AV_NOPTS_VALUE {
                        ((*format).duration as f64) / 1_000_000.0
                    } else {
                        0.0
                    }
                    .max(0.0);

                Ok(Self {
                    format,
                    codec_ctx,
                    swr,
                    packet,
                    frame,
                    stream_index: index,
                    stream_time_base,
                    stream_start_pts,
                    source_rate,
                    source_channels,
                    duration_seconds,
                    eof: false,
                    draining: false,
                    pending: Vec::with_capacity(8192),
                    pending_start: 0,
                    next_out_sample: 0,
                    seek_target_sample: None,
                    swr_scratch: Vec::with_capacity(8192),
                    container_seeks: 0,
                })
            })();
            match init {
                Ok(decoder) => Ok(decoder),
                Err(e) => {
                    ff::swr_free(&mut swr);
                    ff::av_frame_free(&mut frame);
                    ff::av_packet_free(&mut packet);
                    ff::avcodec_free_context(&mut codec_ctx);
                    ff::avformat_close_input(&mut format);
                    Err(e)
                }
            }
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.source_rate
    }

    pub fn channels(&self) -> u16 {
        self.source_channels
    }

    pub fn duration_seconds(&self) -> f64 {
        self.duration_seconds
    }

    pub fn next_sample(&self) -> u64 {
        self.next_out_sample
    }

    #[cfg(test)]
    fn container_seeks(&self) -> u64 {
        self.container_seeks
    }

    fn time_base_secs(&self) -> f64 {
        if self.stream_time_base.den > 0 && self.stream_time_base.num > 0 {
            self.stream_time_base.num as f64 / self.stream_time_base.den as f64
        } else {
            1.0 / (self.source_rate as f64)
        }
    }

    /// Seeks to `target_sample` at the 48 kHz mix rate.
    pub fn seek_to_sample(&mut self, target_sample: u64) -> Result<(), DecodeError> {
        let pending_empty = self.pending_start * 2 >= self.pending.len();
        if self.eof && pending_empty && target_sample >= self.next_out_sample {
            return Ok(());
        }
        if target_sample == self.next_out_sample {
            return Ok(());
        }
        // Small forward step: discard queued/decoded samples instead of seeking the container.
        if target_sample > self.next_out_sample
            && target_sample - self.next_out_sample <= (MIX_SAMPLE_RATE as u64 / 2)
        {
            let skip = (target_sample - self.next_out_sample) as usize;
            let mut discard = vec![0.0_f32; skip.min(4096) * 2];
            let mut rem = skip;
            while rem > 0 {
                let n = rem.min(4096);
                let got = self.read_stereo_into(&mut discard[..n * 2])?;
                rem -= n;
                if got < n {
                    break;
                }
            }
            return Ok(());
        }

        let target_sec = (target_sample as f64) / (MIX_SAMPLE_RATE as f64);
        let pre_roll_sec = if target_sample == 0 {
            0.0
        } else {
            (target_sec - 0.05).max(0.0)
        };
        let tb = self.time_base_secs();
        let seek_ts = self.stream_start_pts + (pre_roll_sec / tb).floor() as i64;
        self.container_seeks += 1;
        // SAFETY: contexts are exclusively owned by `self`.
        unsafe {
            let r = ff::av_seek_frame(
                self.format,
                self.stream_index,
                seek_ts,
                ff::AVSEEK_FLAG_BACKWARD as i32,
            );
            if r < 0 && target_sample > 0 {
                let r2 = ff::av_seek_frame(
                    self.format,
                    self.stream_index,
                    self.stream_start_pts,
                    ff::AVSEEK_FLAG_BACKWARD as i32,
                );
                if r2 < 0 {
                    return Err(av_error("av_seek_frame", r2));
                }
            } else if r < 0 {
                return Err(av_error("av_seek_frame", r));
            }
            ff::avcodec_flush_buffers(self.codec_ctx);
            while ff::avcodec_receive_frame(self.codec_ctx, self.frame) == 0 {
                ff::av_frame_unref(self.frame);
            }
            let r = ff::swr_init(self.swr);
            if r < 0 {
                return Err(av_error("swr_init", r));
            }
        }
        self.pending.clear();
        self.pending_start = 0;
        self.eof = false;
        self.draining = false;
        self.next_out_sample = target_sample;
        self.seek_target_sample = if target_sample > 0 {
            Some(target_sample)
        } else {
            None
        };
        Ok(())
    }

    /// Reads up to `out_interleaved.len() / 2` stereo 48 kHz frames, returning the number of frames read.
    /// Returns fewer than `out_interleaved.len() / 2` only when EOF is reached.
    pub fn read_stereo_into(&mut self, out_interleaved: &mut [f32]) -> Result<usize, DecodeError> {
        let want_frames = out_interleaved.len() / 2;
        if want_frames == 0 {
            return Ok(0);
        }
        let mut written = 0usize;
        while written < want_frames {
            let avail = self.pending.len() / 2 - self.pending_start;
            if avail > 0 {
                let take = avail.min(want_frames - written);
                let src_off = self.pending_start * 2;
                let dst_off = written * 2;
                out_interleaved[dst_off..dst_off + take * 2]
                    .copy_from_slice(&self.pending[src_off..src_off + take * 2]);
                self.pending_start += take;
                self.next_out_sample += take as u64;
                written += take;
                if self.pending_start * 2 >= self.pending.len() {
                    self.pending.clear();
                    self.pending_start = 0;
                }
                continue;
            }
            if self.eof {
                break;
            }
            self.decode_more()?;
        }
        Ok(written)
    }

    fn decode_more(&mut self) -> Result<(), DecodeError> {
        self.pending.clear();
        self.pending_start = 0;
        let tb = self.time_base_secs();
        // SAFETY: contexts exclusively owned by `self`.
        unsafe {
            loop {
                if !self.draining {
                    let r = ff::av_read_frame(self.format, self.packet);
                    if r == ff::AVERROR_EOF {
                        self.draining = true;
                        let r = ff::avcodec_send_packet(self.codec_ctx, ptr::null());
                        if r < 0 && r != ff::AVERROR_EOF {
                            return Err(av_error("avcodec_send_packet", r));
                        }
                    } else if r < 0 {
                        return Err(av_error("av_read_frame", r));
                    } else {
                        let ours = (*self.packet).stream_index == self.stream_index;
                        let r = if ours {
                            ff::avcodec_send_packet(self.codec_ctx, self.packet)
                        } else {
                            0
                        };
                        ff::av_packet_unref(self.packet);
                        if r < 0 && r != ff::AVERROR_EAGAIN {
                            return Err(av_error("avcodec_send_packet", r));
                        }
                        if !ours {
                            continue;
                        }
                    }
                }

                let mut produced = false;
                loop {
                    let r = ff::avcodec_receive_frame(self.codec_ctx, self.frame);
                    if r == ff::AVERROR_EAGAIN {
                        break;
                    }
                    if r == ff::AVERROR_EOF {
                        self.flush_swr()?;
                        self.eof = true;
                        self.seek_target_sample = None;
                        return Ok(());
                    }
                    if r < 0 {
                        return Err(av_error("avcodec_receive_frame", r));
                    }
                    let frame_pts = (*self.frame).pts;
                    let nb_in = (*self.frame).nb_samples.max(0);
                    let delay = ff::swr_get_delay(self.swr, self.source_rate as i64).max(0);
                    let out_cap = (((delay + nb_in as i64) * MIX_SAMPLE_RATE as i64)
                        / self.source_rate as i64
                        + 32) as usize;
                    self.swr_scratch.resize(out_cap * 2, 0.0);
                    let out_ptr = self.swr_scratch.as_mut_ptr() as *mut u8;
                    let in_ptr = (*self.frame).extended_data as *const *const u8;
                    let conv = ff::swr_convert(self.swr, &out_ptr, out_cap as i32, in_ptr, nb_in);
                    ff::av_frame_unref(self.frame);
                    if conv < 0 {
                        return Err(av_error("swr_convert", conv));
                    }
                    let conv = conv as usize;
                    if conv == 0 {
                        continue;
                    }

                    if let Some(target) = self.seek_target_sample {
                        let frame_start = if frame_pts != ff::AV_NOPTS_VALUE {
                            let sec = ((frame_pts - self.stream_start_pts) as f64) * tb;
                            (sec * MIX_SAMPLE_RATE as f64).round() as i64
                        } else {
                            target as i64
                        };
                        let frame_end = frame_start + conv as i64;
                        let want = target as i64;
                        if frame_end <= want {
                            continue;
                        }
                        let skip = (want - frame_start).max(0) as usize;
                        self.pending
                            .extend_from_slice(&self.swr_scratch[skip.min(conv) * 2..conv * 2]);
                        self.seek_target_sample = None;
                    } else {
                        self.pending
                            .extend_from_slice(&self.swr_scratch[..conv * 2]);
                    }
                    produced = !self.pending.is_empty();
                    if produced {
                        break;
                    }
                }
                if produced {
                    return Ok(());
                }
            }
        }
    }

    unsafe fn flush_swr(&mut self) -> Result<(), DecodeError> {
        let max_out = 2048usize;
        self.swr_scratch.resize(max_out * 2, 0.0);
        loop {
            let out_ptr = self.swr_scratch.as_mut_ptr() as *mut u8;
            // SAFETY: null input flushes remaining resampler delay samples.
            let conv =
                unsafe { ff::swr_convert(self.swr, &out_ptr, max_out as i32, ptr::null(), 0) };
            if conv < 0 {
                return Err(av_error("swr_convert(flush)", conv));
            }
            let conv = conv as usize;
            if conv == 0 {
                break;
            }
            if self.seek_target_sample.is_none() {
                self.pending
                    .extend_from_slice(&self.swr_scratch[..conv * 2]);
            }
            if conv < max_out {
                break;
            }
        }
        Ok(())
    }
}

impl Drop for AudioDecoder {
    fn drop(&mut self) {
        // SAFETY: FFmpeg free functions tolerate null pointers and zero the pointer slot.
        unsafe {
            ff::swr_free(&mut self.swr);
            ff::av_frame_free(&mut self.frame);
            ff::av_packet_free(&mut self.packet);
            ff::avcodec_free_context(&mut self.codec_ctx);
            ff::avformat_close_input(&mut self.format);
        }
    }
}

/// Decodes a resampled 48 kHz interleaved stereo `f32` window `[start_sample .. start_sample + count]`.
pub fn read_stereo_window(
    path: &Path,
    start_sample: u64,
    count: usize,
) -> Result<Vec<f32>, DecodeError> {
    let mut decoder = AudioDecoder::open(path)?;
    decoder.seek_to_sample(start_sample)?;
    let mut out = vec![0.0_f32; count * 2];
    let got = decoder.read_stereo_into(&mut out)?;
    out.truncate(got * 2);
    Ok(out)
}

/// Streams `path`'s audio stream once and computes peak amplitudes at `samples_per_second`.
pub fn extract_waveform_peaks(
    path: &Path,
    samples_per_second: u32,
) -> Result<WaveformPeaks, DecodeError> {
    let rate = samples_per_second.clamp(1, MIX_SAMPLE_RATE);
    let mut decoder = AudioDecoder::open(path)?;
    let mut peaks =
        Vec::with_capacity(((decoder.duration_seconds * rate as f64) as usize).saturating_add(16));
    let mut buf = vec![0.0_f32; 4096 * 2];
    let mut sample_idx: u64 = 0;
    let mut current_bucket: u64 = 0;
    let mut bucket_peak: f32 = 0.0;
    loop {
        let got = decoder.read_stereo_into(&mut buf)?;
        if got == 0 {
            break;
        }
        for i in 0..got {
            let bucket = (sample_idx * rate as u64) / MIX_SAMPLE_RATE as u64;
            while current_bucket < bucket {
                peaks.push(bucket_peak.min(1.0));
                bucket_peak = 0.0;
                current_bucket += 1;
            }
            let l = buf[i * 2].abs();
            let r = buf[i * 2 + 1].abs();
            bucket_peak = bucket_peak.max(l.max(r));
            sample_idx += 1;
        }
    }
    if sample_idx > 0 && (peaks.is_empty() || bucket_peak > 0.0) {
        peaks.push(bucket_peak.min(1.0));
    }
    let duration = if decoder.duration_seconds > 0.0 {
        decoder.duration_seconds
    } else {
        (sample_idx as f64) / (MIX_SAMPLE_RATE as f64)
    };
    Ok(WaveformPeaks {
        peaks,
        duration,
        samples_per_second: rate,
    })
}

/// Decodes and downmixes `path` into mono 16 kHz `f32` PCM samples for speech recognition (Whisper/Parakeet).
pub fn decode_mono_16k(path: &Path) -> Result<Vec<f32>, DecodeError> {
    const STRIDE: usize = MIX_SAMPLE_RATE as usize / 16_000; // 48000 / 16000 = 3
    let mut decoder = AudioDecoder::open(path)?;
    let expected = (decoder.duration_seconds * 16_000.0).ceil().max(0.0) as usize;
    let mut mono = Vec::with_capacity(expected.saturating_add(64));
    // Multiple of STRIDE so chunk boundaries stay aligned to 3 stereo frames per 16 kHz sample.
    let mut buf = vec![0.0_f32; STRIDE * 1024 * 2];
    let mut carry_sum = 0.0_f32;
    let mut carry_count = 0usize;
    loop {
        let got = decoder.read_stereo_into(&mut buf)?;
        if got == 0 {
            break;
        }
        for i in 0..got {
            let mid = 0.5 * (buf[i * 2] + buf[i * 2 + 1]);
            carry_sum += mid;
            carry_count += 1;
            if carry_count == STRIDE {
                mono.push(carry_sum / (STRIDE as f32));
                carry_sum = 0.0;
                carry_count = 0;
            }
        }
    }
    Ok(mono)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::fs;
    use std::path::PathBuf;

    fn write_wav_s16(path: &Path, sample_rate: u32, channels: u16, samples: &[i16]) {
        let data_bytes = (samples.len() * 2) as u32;
        let byte_rate = sample_rate * channels as u32 * 2;
        let block_align = channels * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        fs::write(path, out).expect("write wav");
    }

    fn temp_wav_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "dcs_m9_{tag}_{}_{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn decodes_resamples_and_seeks_accurately() {
        let path = temp_wav_path("resample");
        // 2 seconds of 440 Hz mono sine at 44.1 kHz
        let sr = 44_100u32;
        let n = (sr * 2) as usize;
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let amp = if i < (sr / 2) as usize { 0.25 } else { 0.75 };
            let v = (amp * (TAU * 440.0 * t).sin() * 32767.0).round() as i16;
            samples.push(v);
        }
        write_wav_s16(&path, sr, 1, &samples);

        let mut dec = AudioDecoder::open(&path).expect("open decoder");
        assert_eq!(dec.sample_rate(), 44_100);
        assert_eq!(dec.channels(), 1);
        assert!((dec.duration_seconds() - 2.0).abs() < 0.02);

        let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

        // First window (t = 0.05s..0.15s) should have ~0.25 / sqrt(2) amplitude on both L & R channels
        dec.seek_to_sample(2400).expect("seek 0.05s");
        let mut buf = vec![0.0_f32; 4800 * 2];
        let got = dec.read_stereo_into(&mut buf).expect("read early");
        assert_eq!(got, 4800);
        let peak_early = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            (peak_early - 0.25 * inv_sqrt2).abs() < 0.05,
            "early peak {peak_early}"
        );
        // Mono -> duplicated evenly to L and R
        assert!((buf[100] - buf[101]).abs() < 1e-4);

        // Seek into t = 1.0s (48_000 samples) where amplitude stepped up to 0.75
        dec.seek_to_sample(48_000).expect("seek 1.0s");
        let got2 = dec.read_stereo_into(&mut buf).expect("read late");
        assert_eq!(got2, 4800);
        let peak_late = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            (peak_late - 0.75 * inv_sqrt2).abs() < 0.05,
            "late peak {peak_late}"
        );

        // Seek back to t = 0.1s (4_800) to confirm backward seek
        dec.seek_to_sample(4_800).expect("seek back");
        let got3 = dec.read_stereo_into(&mut buf).expect("read back");
        assert_eq!(got3, 4800);
        let peak_back = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(
            (peak_back - 0.25 * inv_sqrt2).abs() < 0.05,
            "back peak {peak_back}"
        );

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn extracts_waveform_peaks_from_audio() {
        let path = temp_wav_path("waveform");
        let sr = 48_000u32;
        let mut samples = Vec::with_capacity(sr as usize * 2);
        for i in 0..sr as usize {
            let amp = if i < (sr / 2) as usize { 0.1 } else { 0.8 };
            let v = (amp * (TAU * 220.0 * (i as f32 / sr as f32)).sin() * 32767.0).round() as i16;
            samples.push(v);
            samples.push(v);
        }
        write_wav_s16(&path, sr, 2, &samples);

        let wf = extract_waveform_peaks(&path, 100).expect("extract peaks");
        assert_eq!(wf.samples_per_second, 100);
        assert!((wf.duration - 1.0).abs() < 0.02);
        assert!(
            (99..=101).contains(&wf.peaks.len()),
            "len {}",
            wf.peaks.len()
        );
        let first_quarter = wf.peaks[10..40].iter().copied().fold(0.0_f32, f32::max);
        let last_quarter = wf.peaks[60..90].iter().copied().fold(0.0_f32, f32::max);
        assert!((first_quarter - 0.1).abs() < 0.03, "first {first_quarter}");
        assert!((last_quarter - 0.8).abs() < 0.03, "last {last_quarter}");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn decodes_mono_16k_pcm_for_transcription() {
        let path = temp_wav_path("mono16k");
        let sr = 48_000u32;
        let mut samples = Vec::with_capacity(sr as usize * 2);
        for i in 0..sr as usize {
            let v = (0.5 * (TAU * 300.0 * (i as f32 / sr as f32)).sin() * 32767.0).round() as i16;
            samples.push(v);
            samples.push(v);
        }
        write_wav_s16(&path, sr, 2, &samples);

        let pcm = decode_mono_16k(&path).expect("decode mono 16k");
        assert!(
            (15_950..=16_050).contains(&pcm.len()),
            "expected ~16000 samples for 1s audio, got {}",
            pcm.len()
        );
        let peak = pcm.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!((peak - 0.5).abs() < 0.03, "expected peak ~0.5, got {peak}");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn seek_past_eof_does_not_reseek_container_each_block() {
        let path = temp_wav_path("eof_seek");
        let sr = 48_000u32;
        let mut samples = Vec::with_capacity(sr as usize * 2);
        for i in 0..sr as usize {
            let v = (0.4 * (TAU * 440.0 * (i as f32 / sr as f32)).sin() * 32767.0).round() as i16;
            samples.push(v);
            samples.push(v);
        }
        write_wav_s16(&path, sr, 2, &samples);

        let mut dec = AudioDecoder::open(&path).expect("open decoder");
        let mut drain = vec![0.0_f32; 4096 * 2];
        while dec.read_stereo_into(&mut drain).expect("read") > 0 {}
        let eof_sample = dec.next_sample();
        assert_eq!(eof_sample, 48_000);
        assert_eq!(dec.container_seeks(), 0);

        // Advancing 512-sample blocks past EOF must be a no-op without calling av_seek_frame.
        for block in 0..20u64 {
            let target = eof_sample + block * 512;
            dec.seek_to_sample(target).expect("seek past eof");
            let mut block_buf = vec![0.0_f32; 512 * 2];
            assert_eq!(dec.read_stereo_into(&mut block_buf).expect("read eof"), 0);
        }
        // Even a larger jump past EOF must not seek the container.
        dec.seek_to_sample(eof_sample + 100_000)
            .expect("far seek past eof");
        assert_eq!(dec.container_seeks(), 0);

        // Seeking back into the audio still seeks the container and yields samples.
        dec.seek_to_sample(24_000).expect("seek back");
        assert_eq!(dec.container_seeks(), 1);
        let mut back_buf = vec![0.0_f32; 512 * 2];
        assert_eq!(dec.read_stereo_into(&mut back_buf).expect("read back"), 512);

        let _ = fs::remove_file(&path);
    }
}
