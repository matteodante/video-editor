//! The codec libraries `scripts/build-ffmpeg-shared*.sh` link into libavcodec (`scripts/ffmpeg-codec-libs.sh`): each
//! one is found by name, and each one encodes or decodes a few real frames here.

use crate as ff;
use std::ffi::{CString, c_int};
use std::ptr;

const SIDE: c_int = 64;

fn encoder(name: &str) -> *const ff::AVCodec {
    let name = CString::new(name).unwrap();
    // SAFETY: a NUL-terminated name; the result is a static codec description or null.
    unsafe { ff::avcodec_find_encoder_by_name(name.as_ptr()) }
}

fn decoder(name: &str) -> *const ff::AVCodec {
    let name = CString::new(name).unwrap();
    // SAFETY: as in `encoder`.
    unsafe { ff::avcodec_find_decoder_by_name(name.as_ptr()) }
}

struct Context(*mut ff::AVCodecContext);

impl Context {
    fn new(codec: *const ff::AVCodec) -> Self {
        assert!(!codec.is_null());
        // SAFETY: a codec from the lookups above.
        let context = unsafe { ff::avcodec_alloc_context3(codec) };
        assert!(!context.is_null());
        Context(context)
    }

    fn set(&self, name: &str, value: &str) {
        let (name, value) = (CString::new(name).unwrap(), CString::new(value).unwrap());
        // SAFETY: the codec's private options, set before avcodec_open2.
        let r = unsafe { ff::av_opt_set((*self.0).priv_data, name.as_ptr(), value.as_ptr(), 0) };
        assert!(r >= 0, "option {name:?}: {r}");
    }

    fn open(&self) {
        // SAFETY: a context allocated for this codec and filled in by the caller.
        let r = unsafe { ff::avcodec_open2(self.0, (*self.0).codec, ptr::null_mut()) };
        assert_eq!(r, 0, "avcodec_open2");
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: owned here; frees the context and sets the pointer to null.
        unsafe { ff::avcodec_free_context(&mut self.0) }
    }
}

struct Frame(*mut ff::AVFrame);

impl Frame {
    fn new() -> Self {
        // SAFETY: allocation only.
        let frame = unsafe { ff::av_frame_alloc() };
        assert!(!frame.is_null());
        Frame(frame)
    }

    /// A flat 8-bit picture: luma `y`, neutral chroma, and for `yuva420p` an alpha of `left` in the left half and
    /// `right` in the right half.
    fn picture(format: ff::AVPixelFormat::Type, pts: i64, y: u8, (left, right): (u8, u8)) -> Self {
        let frame = Frame::new();
        // SAFETY: the frame's planes are allocated by av_frame_get_buffer and written within their rows.
        unsafe {
            let f = frame.0;
            (*f).format = format;
            (*f).width = SIDE;
            (*f).height = SIDE;
            (*f).pts = pts;
            assert!(ff::av_frame_get_buffer(f, 0) >= 0);
            for plane in 0..4 {
                let data = (*f).data[plane];
                if data.is_null() {
                    continue;
                }
                let side = if plane == 1 || plane == 2 {
                    SIDE / 2
                } else {
                    SIDE
                };
                for row in 0..side {
                    let line = std::slice::from_raw_parts_mut(
                        data.add((row * (*f).linesize[plane]) as usize),
                        side as usize,
                    );
                    for (x, sample) in line.iter_mut().enumerate() {
                        *sample = match plane {
                            0 => y,
                            3 if x < SIDE as usize / 2 => left,
                            3 => right,
                            _ => 128,
                        };
                    }
                }
            }
        }
        frame
    }

    fn sample(&self, plane: usize, x: c_int, y: c_int) -> u8 {
        // SAFETY: a decoded frame of SIDE x SIDE; (x, y) lies inside the plane.
        unsafe { *(*self.0).data[plane].add((y * (*self.0).linesize[plane] + x) as usize) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: owned here.
        unsafe { ff::av_frame_free(&mut self.0) }
    }
}

struct Packet(*mut ff::AVPacket);

impl Drop for Packet {
    fn drop(&mut self) {
        // SAFETY: owned here.
        unsafe { ff::av_packet_free(&mut self.0) }
    }
}

/// Sends every frame and then the flush to an open encoder, and returns every packet it gives back.
fn encode(context: &Context, frames: &[Frame]) -> Vec<Packet> {
    let mut packets = Vec::new();
    for frame in frames.iter().map(|f| f.0).chain([ptr::null_mut()]) {
        // SAFETY: an open encoder; frames of its format, then null to flush.
        unsafe {
            assert_eq!(
                ff::avcodec_send_frame(context.0, frame),
                0,
                "avcodec_send_frame"
            );
            loop {
                let packet = Packet(ff::av_packet_alloc());
                assert!(!packet.0.is_null());
                let r = ff::avcodec_receive_packet(context.0, packet.0);
                if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF {
                    break;
                }
                assert_eq!(r, 0, "avcodec_receive_packet");
                packets.push(packet);
            }
        }
    }
    packets
}

/// Sends every packet and then the flush to an open decoder, and returns every frame it gives back.
fn decode(context: &Context, packets: &[Packet]) -> Vec<Frame> {
    let mut frames = Vec::new();
    for packet in packets.iter().map(|p| p.0).chain([ptr::null_mut()]) {
        // SAFETY: an open decoder; packets of its stream, then null to flush.
        unsafe {
            assert_eq!(
                ff::avcodec_send_packet(context.0, packet),
                0,
                "avcodec_send_packet"
            );
            loop {
                let frame = Frame::new();
                let r = ff::avcodec_receive_frame(context.0, frame.0);
                if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF {
                    break;
                }
                assert_eq!(r, 0, "avcodec_receive_frame");
                frames.push(frame);
            }
        }
    }
    frames
}

fn video_encoder(name: &str, format: ff::AVPixelFormat::Type) -> Context {
    let context = Context::new(encoder(name));
    // SAFETY: plain fields of a context not yet opened.
    unsafe {
        let c = context.0;
        (*c).width = SIDE;
        (*c).height = SIDE;
        (*c).pix_fmt = format;
        (*c).time_base = ff::AVRational { num: 1, den: 30 };
        (*c).framerate = ff::AVRational { num: 30, den: 1 };
        (*c).thread_count = 1;
    }
    context
}

#[test]
fn the_codec_libraries_are_found_by_name() {
    use ff::AVCodecID as Id;
    for (name, id) in [
        ("libvpx-vp9", Id::AV_CODEC_ID_VP9),
        ("libsvtav1", Id::AV_CODEC_ID_AV1),
        ("libopus", Id::AV_CODEC_ID_OPUS),
    ] {
        let codec = encoder(name);
        assert!(!codec.is_null(), "no encoder {name}");
        // SAFETY: a static codec description.
        assert_eq!(unsafe { (*codec).id }, id, "encoder {name}");
    }
    for (name, id) in [
        ("libvpx-vp9", Id::AV_CODEC_ID_VP9),
        ("libdav1d", Id::AV_CODEC_ID_AV1),
        ("libopus", Id::AV_CODEC_ID_OPUS),
    ] {
        let codec = decoder(name);
        assert!(!codec.is_null(), "no decoder {name}");
        // SAFETY: as above.
        assert_eq!(unsafe { (*codec).id }, id, "decoder {name}");
    }
}

#[test]
fn the_configuration_names_the_codec_libraries_and_stays_lgpl() {
    let info = crate::check::verify_build().unwrap();
    assert_eq!(info.license, "LGPL version 2.1 or later");
    for flag in [
        "--enable-libvpx",
        "--enable-libdav1d",
        "--enable-libsvtav1",
        "--enable-libopus",
    ] {
        assert!(
            info.configuration.contains(flag),
            "{flag} missing: {}",
            info.configuration
        );
    }
    for flag in ["--enable-gpl", "--enable-nonfree"] {
        assert!(
            !info.configuration.contains(flag),
            "{flag} present: {}",
            info.configuration
        );
    }
}

#[test]
fn libvpx_vp9_carries_alpha_through_an_encode_and_decode() {
    let encoder = video_encoder("libvpx-vp9", ff::AVPixelFormat::AV_PIX_FMT_YUVA420P);
    encoder.set("deadline", "realtime");
    encoder.set("cpu-used", "8");
    encoder.open();
    let frames: Vec<Frame> = (0..3)
        .map(|i| Frame::picture(ff::AVPixelFormat::AV_PIX_FMT_YUVA420P, i, 90, (255, 64)))
        .collect();
    let packets = encode(&encoder, &frames);
    assert_eq!(packets.len(), frames.len());
    for packet in &packets {
        let mut size = 0usize;
        // SAFETY: a packet the encoder returned; the side data stays owned by it.
        let alpha = unsafe {
            ff::av_packet_get_side_data(
                packet.0,
                ff::AVPacketSideDataType::AV_PKT_DATA_MATROSKA_BLOCKADDITIONAL,
                &mut size,
            )
        };
        assert!(
            !alpha.is_null() && size > 0,
            "a VP9 packet without its alpha stream"
        );
    }

    let decoder = Context::new(decoder("libvpx-vp9"));
    decoder.open();
    let decoded = decode(&decoder, &packets);
    assert_eq!(decoded.len(), frames.len());
    for frame in &decoded {
        // SAFETY: a decoded frame.
        assert_eq!(
            unsafe { (*frame.0).format },
            ff::AVPixelFormat::AV_PIX_FMT_YUVA420P
        );
        let (left, right) = (
            frame.sample(3, SIDE / 4, SIDE / 2),
            frame.sample(3, 3 * SIDE / 4, SIDE / 2),
        );
        assert!(
            left.abs_diff(255) <= 4 && right.abs_diff(64) <= 4,
            "alpha {left}, {right}"
        );
        assert!(frame.sample(0, SIDE / 2, SIDE / 2).abs_diff(90) <= 4);
    }
}

#[test]
fn libsvtav1_encodes_what_libdav1d_decodes() {
    let encoder = video_encoder("libsvtav1", ff::AVPixelFormat::AV_PIX_FMT_YUV420P);
    encoder.set("preset", "12");
    encoder.set("svtav1-params", "lp=1");
    encoder.open();
    let lumas = [40u8, 110, 180, 230];
    let frames: Vec<Frame> = lumas
        .iter()
        .enumerate()
        .map(|(i, &y)| Frame::picture(ff::AVPixelFormat::AV_PIX_FMT_YUV420P, i as i64, y, (0, 0)))
        .collect();
    let packets = encode(&encoder, &frames);
    assert!(!packets.is_empty());

    let decoder = Context::new(decoder("libdav1d"));
    // SAFETY: a plain field of a context not yet opened.
    unsafe { (*decoder.0).thread_count = 1 };
    decoder.open();
    let decoded = decode(&decoder, &packets);
    assert_eq!(decoded.len(), lumas.len());
    for (frame, &y) in decoded.iter().zip(&lumas) {
        // SAFETY: a decoded frame.
        let (width, height) = unsafe { ((*frame.0).width, (*frame.0).height) };
        assert_eq!((width, height), (SIDE, SIDE));
        let got = frame.sample(0, SIDE / 2, SIDE / 2);
        assert!(got.abs_diff(y) <= 4, "luma {got}, encoded {y}");
    }
}

#[test]
fn libopus_encodes_what_it_decodes() {
    let encoder = Context::new(encoder("libopus"));
    // SAFETY: plain fields and the channel layout of a context not yet opened.
    let frame_size = unsafe {
        let c = encoder.0;
        (*c).sample_rate = 48_000;
        (*c).sample_fmt = ff::AVSampleFormat::AV_SAMPLE_FMT_FLT;
        (*c).bit_rate = 96_000;
        (*c).time_base = ff::AVRational {
            num: 1,
            den: 48_000,
        };
        ff::av_channel_layout_default(&mut (*c).ch_layout, 2);
        encoder.open();
        (*c).frame_size
    };
    assert!(frame_size > 0);
    let tone = |n: i64| 0.5 * (n as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).sin();
    let frames: Vec<Frame> = (0..10i64)
        .map(|k| {
            let frame = Frame::new();
            // SAFETY: an interleaved float frame allocated by av_frame_get_buffer and written within its samples.
            unsafe {
                let f = frame.0;
                (*f).format = ff::AVSampleFormat::AV_SAMPLE_FMT_FLT;
                (*f).nb_samples = frame_size;
                (*f).sample_rate = 48_000;
                (*f).pts = k * frame_size as i64;
                assert_eq!(
                    ff::av_channel_layout_copy(&mut (*f).ch_layout, &(*encoder.0).ch_layout),
                    0
                );
                assert!(ff::av_frame_get_buffer(f, 0) >= 0);
                let samples = std::slice::from_raw_parts_mut(
                    (*f).data[0] as *mut f32,
                    2 * frame_size as usize,
                );
                for (i, pair) in samples.chunks_mut(2).enumerate() {
                    pair.fill(tone(k * frame_size as i64 + i as i64));
                }
            }
            frame
        })
        .collect();
    let packets = encode(&encoder, &frames);
    assert!(!packets.is_empty());

    let decoder = Context::new(decoder("libopus"));
    // SAFETY: the decoder takes a copy of the encoder's OpusHead, padded as FFmpeg asks.
    unsafe {
        let (head, size) = ((*encoder.0).extradata, (*encoder.0).extradata_size);
        assert!(!head.is_null() && size > 0);
        let copy =
            ff::av_mallocz(size as usize + ff::AV_INPUT_BUFFER_PADDING_SIZE as usize) as *mut u8;
        assert!(!copy.is_null());
        ptr::copy_nonoverlapping(head, copy, size as usize);
        (*decoder.0).extradata = copy;
        (*decoder.0).extradata_size = size;
        (*decoder.0).sample_rate = 48_000;
        ff::av_channel_layout_default(&mut (*decoder.0).ch_layout, 2);
    }
    decoder.open();
    let decoded = decode(&decoder, &packets);
    let mut samples = Vec::new();
    for frame in &decoded {
        // SAFETY: an interleaved decoded frame of nb_samples stereo samples in its own format.
        unsafe {
            let f = frame.0;
            let n = 2 * (*f).nb_samples as usize;
            match (*f).format {
                ff::AVSampleFormat::AV_SAMPLE_FMT_FLT => samples
                    .extend_from_slice(std::slice::from_raw_parts((*f).data[0] as *const f32, n)),
                ff::AVSampleFormat::AV_SAMPLE_FMT_S16 => samples.extend(
                    std::slice::from_raw_parts((*f).data[0] as *const i16, n)
                        .iter()
                        .map(|&s| s as f32 / 32768.0),
                ),
                other => panic!("libopus decoded sample format {other}"),
            }
        }
    }
    let encoded = 2 * 10 * frame_size as usize;
    assert!(
        samples.len() + 2 * 960 >= encoded,
        "{} of {encoded} samples back",
        samples.len()
    );
    let middle = &samples[samples.len() / 4..3 * samples.len() / 4];
    let rms = (middle.iter().map(|s| s * s).sum::<f32>() / middle.len() as f32).sqrt();
    assert!(
        (rms - 0.5 / 2f32.sqrt()).abs() < 0.05,
        "rms {rms} of a 0.5 sine"
    );
}
