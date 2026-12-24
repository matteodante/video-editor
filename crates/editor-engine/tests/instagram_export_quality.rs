#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end verification of H.264/HEVC GOP, B-frames, H.264 level 4.2 for 1080x1920@60,
//! edit-list-free MP4 muxing (`no_edit_list`), and measured A/V sync after AAC priming trim.

#[cfg(any(target_os = "macos", windows))]
mod suite {
    use editor_core::project::RenderProject;
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
    };
    use editor_engine::source::backend_for;
    use editor_ffmpeg_sys as ff;
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use editor_media::decode::VideoDecoder;
    use editor_media::probe::probe_media;
    use serde_json::json;
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::AtomicBool;

    /// 48 kHz 16-bit stereo WAV with silence except a 1 kHz burst starting at `clap_seconds`.
    fn write_clap_wav(path: &Path, total_seconds: f64, clap_seconds: f64) {
        let rate = 48_000_u32;
        let frames = (total_seconds * f64::from(rate)).round() as usize;
        let clap_start = (clap_seconds * f64::from(rate)).round() as usize;
        let clap_len = 240_usize; // 5 ms burst
        let mut pcm = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = if i >= clap_start && i < clap_start + clap_len {
                let env = (1.0 - (i - clap_start) as f64 / clap_len as f64).max(0.0);
                let s = (std::f64::consts::TAU * 1_000.0 * (i - clap_start) as f64
                    / f64::from(rate))
                .sin();
                (0.9 * env * s * 32_767.0).round() as i16
            } else {
                0_i16
            };
            pcm.extend_from_slice(&v.to_le_bytes());
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        let mut wav = Vec::with_capacity(44 + pcm.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);
        std::fs::write(path, wav).expect("write clap wav");
    }

    /// Walks ISO BMFF container boxes recursively and counts occurrences of `target_fourcc`
    /// inside container boxes (never scanning `mdat` payload bytes).
    fn count_mp4_boxes(bytes: &[u8], target: &[u8; 4]) -> usize {
        const CONTAINERS: &[[u8; 4]] = &[
            *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"edts", *b"udta",
        ];
        let mut count = 0;
        let mut pos = 0;
        while pos + 8 <= bytes.len() {
            let size32 =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                    as usize;
            let fourcc = [
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ];
            let (box_size, header_len) = if size32 == 1 && pos + 16 <= bytes.len() {
                let s64 = u64::from_be_bytes([
                    bytes[pos + 8],
                    bytes[pos + 9],
                    bytes[pos + 10],
                    bytes[pos + 11],
                    bytes[pos + 12],
                    bytes[pos + 13],
                    bytes[pos + 14],
                    bytes[pos + 15],
                ]) as usize;
                (s64, 16)
            } else if size32 == 0 {
                (bytes.len() - pos, 8)
            } else {
                (size32, 8)
            };
            if box_size < header_len || pos + box_size > bytes.len() {
                break;
            }
            if &fourcc == target {
                count += 1;
            }
            if CONTAINERS.contains(&fourcc) {
                count += count_mp4_boxes(&bytes[pos + header_len..pos + box_size], target);
            }
            pos += box_size;
        }
        count
    }

    struct StreamInspection {
        video_level: i32,
        reordered_packets: usize,
        video_start_sec: f64,
        audio_start_sec: f64,
    }

    /// Reads H.264 `codecpar->level`, packet PTS/DTS reordering (B-frames), and stream start times.
    fn inspect_mp4_streams(path: &Path) -> StreamInspection {
        let c_path = CString::new(path.to_string_lossy().as_bytes()).expect("cstr");
        unsafe {
            let mut fmt: *mut ff::AVFormatContext = ptr::null_mut();
            assert!(
                ff::avformat_open_input(&mut fmt, c_path.as_ptr(), ptr::null(), ptr::null_mut())
                    >= 0
            );
            assert!(ff::avformat_find_stream_info(fmt, ptr::null_mut()) >= 0);

            let mut video_idx = None;
            let mut audio_idx = None;
            let mut video_level = -1;
            let mut video_start_sec = 0.0;
            let mut audio_start_sec = 0.0;
            for i in 0..(*fmt).nb_streams as usize {
                let s = *(*fmt).streams.add(i);
                let cp = (*s).codecpar;
                let tb = f64::from((*s).time_base.num) / f64::from((*s).time_base.den.max(1));
                let start = if (*s).start_time != ff::AV_NOPTS_VALUE {
                    (*s).start_time as f64 * tb
                } else {
                    0.0
                };
                if (*cp).codec_type == ff::AVMediaType::AVMEDIA_TYPE_VIDEO {
                    video_idx = Some(i as i32);
                    video_level = (*cp).level;
                    video_start_sec = start;
                } else if (*cp).codec_type == ff::AVMediaType::AVMEDIA_TYPE_AUDIO {
                    audio_idx = Some(i as i32);
                    audio_start_sec = start;
                }
            }
            let v_idx = video_idx.expect("video stream");
            let _ = audio_idx.expect("audio stream");

            let pkt = ff::av_packet_alloc();
            let mut reordered_packets = 0usize;
            while ff::av_read_frame(fmt, pkt) >= 0 {
                if (*pkt).stream_index == v_idx
                    && (*pkt).pts != ff::AV_NOPTS_VALUE
                    && (*pkt).dts != ff::AV_NOPTS_VALUE
                    && (*pkt).pts != (*pkt).dts
                {
                    reordered_packets += 1;
                }
                ff::av_packet_unref(pkt);
            }
            ff::av_packet_free(&mut (pkt as *mut _));
            ff::avformat_close_input(&mut fmt);

            StreamInspection {
                video_level,
                reordered_packets,
                video_start_sec,
                audio_start_sec,
            }
        }
    }

    #[test]
    fn instagram_1080x1920_60fps_h264_sets_level_42_gop_bframes_and_no_editlist_av_sync() {
        let dir = std::env::temp_dir().join(format!("editor-ig-quality-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        let wav = dir.join("clap.wav");
        // 2.5 seconds (150 frames @ 60 fps), audio clap at exactly 1.000 s.
        write_clap_wav(&wav, 2.5, 1.0);

        let proj_json = json!({
            "schemaVersion": "2.1",
            "id": "ig-reel-test",
            "name": "Instagram Reel Quality",
            "revision": 1,
            "metadata": {
                "width": 1080,
                "height": 1920,
                "fps": 60,
                "backgroundColor": "#101010"
            },
            "media": { "a0": wav.to_string_lossy() },
            "timeline": {
                "tracks": [
                    { "id": "v1", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] },
                    { "id": "a1", "kind": "audio", "visible": true, "solo": false, "muted": false, "order": 1, "items": [] }
                ],
                "items": [
                    // White flash on frames 60..63 (starting at exactly t = 1.000 s).
                    {
                        "id": "flash",
                        "trackId": "v1",
                        "from": 60,
                        "durationInFrames": 3,
                        "type": "shape",
                        "shapeType": "rectangle",
                        "fillColor": "#ffffff"
                    },
                    {
                        "id": "clap",
                        "trackId": "a1",
                        "from": 0,
                        "durationInFrames": 150,
                        "type": "audio",
                        "mediaId": "a0",
                        "sourceStart": 0,
                        "sourceDuration": 150,
                        "sourceFps": 60,
                        "speed": 1
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [],
                "markers": []
            }
        })
        .to_string();

        let project = RenderProject::parse(&proj_json).expect("parse");
        let files = HashMap::from([("a0".to_string(), wav.clone())]);
        let gpu = Gpu::new(false).expect("gpu");

        let out_ig = dir.join("reel-no-elst.mp4");
        let opts_ig = ExportOptions {
            codec: ExportCodec::H264,
            audio_codec: ExportAudioCodec::Aac,
            bits_per_pixel: 0.2,
            bit_rate: Some(20_000_000),
            audio_bit_rate: 128_000,
            size: Some((1080, 1920)),
            hdr: None,
            no_edit_list: true,
        };
        let cancel = AtomicBool::new(false);
        export_project_with_options(
            &gpu,
            &project,
            files.clone(),
            0..150,
            &out_ig,
            &opts_ig,
            &cancel,
            |_| {},
        )
        .expect("instagram h264 export");

        // 1. Zero MP4 `elst` edit list boxes.
        let bytes = std::fs::read(&out_ig).expect("read mp4");
        assert_eq!(
            count_mp4_boxes(&bytes, b"elst"),
            0,
            "Instagram profile MP4 must contain zero `elst` edit-list atoms"
        );

        // 2. H.264 level >= 42 (4.2), B-frames present (reordered packets), GOP ~60 frames (1.0 s).
        let stream = inspect_mp4_streams(&out_ig);
        assert!(
            stream.video_level >= 42,
            "1080x1920 @ 60fps H.264 must report level >= 42 (4.2), got {}",
            stream.video_level
        );
        assert!(
            stream.reordered_packets > 0,
            "H.264 export must emit B-frames (reordered PTS/DTS packets)"
        );
        let probed = probe_media(&out_ig).expect("probe mp4");
        assert_eq!((probed.width, probed.height), (1080, 1920));
        assert!(
            (probed.fps - 60.0).abs() < 0.1,
            "expected 60 fps, got {}",
            probed.fps
        );
        assert!(
            probed.keyframe_timestamps.len() >= 2 && probed.keyframe_timestamps.len() <= 5,
            "expected ~1s GOP (2-5 keyframes over 2.5s), got {:?}",
            probed.keyframe_timestamps
        );
        assert!(
            (probed.gop_interval - 1.0).abs() < 0.25,
            "expected GOP interval ~1.0s (60 frames), got {}s (keyframes: {:?})",
            probed.gop_interval,
            probed.keyframe_timestamps
        );

        // 3. Measure actual A/V sync on the edit-list-free MP4!
        let decoded_audio =
            editor_media::audio::decode_mono(&out_ig, 48_000).expect("decode audio");
        let (peak_idx, peak_amp) =
            decoded_audio
                .iter()
                .enumerate()
                .fold((0usize, 0.0_f32), |(bi, bv), (i, &s)| {
                    let a = s.abs();
                    if a > bv { (i, a) } else { (bi, bv) }
                });
        assert!(peak_amp > 0.2, "clap peak missing: {peak_amp}");
        let audio_clap_sec = peak_idx as f64 / 48_000.0;

        // Decode video frames around 1.0 s to verify frame 60 (white flash) lands at 1.000 s.
        let importer = Importer::new(&gpu).expect("importer");
        let backend = backend_for(&importer).expect("backend");
        let mut vdec = VideoDecoder::open(&out_ig, backend).expect("open video");
        let mut flash_pts_sec = None;
        let mut idx = 0usize;
        while let Some(frame) = vdec.next_frame().expect("decode frame") {
            let planes = frame.surface.read_planes(&frame.info).expect("read planes");
            // Sample center pixel luma (Y plane).
            let y_center = planes[0][(1920 / 2) * 1080 + (1080 / 2)];
            if y_center > 200 && flash_pts_sec.is_none() {
                let tb = frame.info.time_base;
                flash_pts_sec = Some(frame.info.pts as f64 * tb.num as f64 / tb.den as f64);
                break;
            }
            idx += 1;
            if idx > 90 {
                break;
            }
        }
        let video_flash_sec = flash_pts_sec.expect("white flash frame found");
        let av_delta_ms = (audio_clap_sec - video_flash_sec).abs() * 1000.0;
        eprintln!(
            "[instagram-quality] level={} reordered={} gop={:.3}s v_start={:.4}s a_start={:.4}s flash={:.4}s clap={:.4}s av_delta={:.2}ms",
            stream.video_level,
            stream.reordered_packets,
            probed.gop_interval,
            stream.video_start_sec,
            stream.audio_start_sec,
            video_flash_sec,
            audio_clap_sec,
            av_delta_ms
        );
        assert!(
            (video_flash_sec - 1.0).abs() < 0.02,
            "white flash expected near 1.000s, got {video_flash_sec:.4}s"
        );
        assert!(
            av_delta_ms < 8.0,
            "edit-list-free MP4 A/V sync drift too large: {av_delta_ms:.2}ms (video={video_flash_sec:.4}s, audio={audio_clap_sec:.4}s)"
        );

        // 4. Standard HEVC export also uses ~1s GOP and emits B-frames.
        let out_hevc = dir.join("hevc-60fps.mp4");
        let opts_hevc = ExportOptions {
            codec: ExportCodec::HevcMain10,
            audio_codec: ExportAudioCodec::Aac,
            bits_per_pixel: 0.2,
            bit_rate: Some(25_000_000),
            audio_bit_rate: 192_000,
            size: Some((1080, 1920)),
            hdr: None,
            no_edit_list: false,
        };
        export_project_with_options(
            &gpu,
            &project,
            files,
            0..150,
            &out_hevc,
            &opts_hevc,
            &cancel,
            |_| {},
        )
        .expect("hevc export");
        let hevc_stream = inspect_mp4_streams(&out_hevc);
        assert!(
            hevc_stream.reordered_packets > 0,
            "HEVC export must emit B-frames (reordered PTS/DTS packets)"
        );
        let hevc_probed = probe_media(&out_hevc).expect("probe hevc");
        assert!(
            (hevc_probed.gop_interval - 1.0).abs() < 0.25,
            "expected HEVC GOP ~1.0s, got {}s (keyframes: {:?})",
            hevc_probed.gop_interval,
            hevc_probed.keyframe_timestamps
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
