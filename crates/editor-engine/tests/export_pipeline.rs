#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
};
use editor_gpu::device::Gpu;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

fn write_stereo_wav_s16(path: &Path, sample_rate: u32, seconds: f32, amp: f32) {
    let total_frames = (sample_rate as f32 * seconds) as usize;
    let data_bytes = (total_frames * 2 * 2) as u32;
    let byte_rate = sample_rate * 4;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..total_frames {
        let t = i as f32 / sample_rate as f32;
        let v = (amp * (TAU * 440.0 * t).sin() * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, out).expect("write test wav");
}

fn sample_project_json(duration_frames: i64) -> String {
    format!(
        r##"{{
        "schemaVersion": "2.1",
        "id": "m10-export-test",
        "name": "M10 Export Test",
        "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
        "timeline": {{
            "masterBusDb": 0.0,
            "tracks": [
                {{ "id": "v0", "order": 1, "muted": false, "solo": false, "volume": 0 }},
                {{ "id": "a0", "order": 0, "muted": false, "solo": false, "volume": 0 }}
            ],
            "items": [
                {{
                    "id": "shape0", "trackId": "v0", "from": 0, "durationInFrames": {duration_frames},
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#2288ff",
                    "transform": {{ "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }}
                }},
                {{
                    "id": "aud0", "trackId": "a0", "from": 0, "durationInFrames": {duration_frames},
                    "type": "audio", "mediaId": "m0", "volume": 0
                }}
            ]
        }}
    }}"##
    )
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn exports_multicodec_with_muxed_audio_and_supports_cancel_and_soak() {
    let gpu = Gpu::new(false).expect("GPU");
    let pid = std::process::id();
    let wav_path = std::env::temp_dir().join(format!("dcs_m10_tone_{pid}.wav"));
    write_stereo_wav_s16(&wav_path, 48_000, 5.0, 0.5);

    let project_12 = Project::parse(&sample_project_json(12)).expect("project 12");
    let files = HashMap::from([("m0".to_string(), wav_path.clone())]);

    #[cfg(windows)]
    {
        let cancel = AtomicBool::new(false);
        let prores_out = std::env::temp_dir().join(format!("dcs_m10_prores_{pid}.mov"));
        let prores_opts = ExportOptions {
            codec: ExportCodec::ProRes422,
            audio_codec: ExportAudioCodec::PcmS16Le,
            bits_per_pixel: 0.25,
            bit_rate: None,
            audio_bit_rate: 192_000,
            size: None,
        };
        assert!(
            export_project_with_options(
                &gpu,
                &project_12,
                files.clone(),
                0..12,
                &prores_out,
                &prores_opts,
                &cancel,
                |_| {},
            )
            .is_err(),
            "ProRes must be refused on Windows"
        );
    }

    let cases = [
        (
            "hevc",
            ExportCodec::HevcMain10,
            ExportAudioCodec::Aac,
            "mp4",
            "hevc",
        ),
        (
            "h264",
            ExportCodec::H264,
            ExportAudioCodec::Aac,
            "mp4",
            "avc",
        ),
        #[cfg(target_os = "macos")]
        (
            "prores422",
            ExportCodec::ProRes422,
            ExportAudioCodec::PcmS16Le,
            "mov",
            "prores",
        ),
    ];
    for (tag, codec, audio_codec, ext, expected_probe_codec) in cases {
        let out = std::env::temp_dir().join(format!("dcs_m10_multi_{tag}_{pid}.{ext}"));
        let _ = fs::remove_file(&out);
        let cancel = AtomicBool::new(false);
        let opts = ExportOptions {
            codec,
            audio_codec,
            bits_per_pixel: 0.25,
            bit_rate: None,
            audio_bit_rate: 192_000,
            size: None,
        };
        let mut progress_count = 0usize;
        let summary = export_project_with_options(
            &gpu,
            &project_12,
            files.clone(),
            0..12,
            &out,
            &opts,
            &cancel,
            |p| {
                progress_count = p.done_frames;
            },
        )
        .unwrap_or_else(|e| panic!("export {tag} failed: {e}"));
        assert_eq!(summary.frames, 12);
        assert_eq!(progress_count, 12);
        assert!(summary.bytes > 0);
        assert!(summary.audio_samples > 0);
        assert_eq!(summary.working_format, WorkingFormat::Float16);

        let probed = editor_media::probe::probe_media(&out).expect("probe");
        assert_eq!(probed.codec.as_deref(), Some(expected_probe_codec));
        assert_eq!(probed.audio_channels, Some(2));

        let mut adec = editor_media::audio::AudioDecoder::open(&out).expect("open audio");
        let mut pcm = vec![0.0_f32; 4096 * 2];
        let got = adec.read_stereo_into(&mut pcm).expect("read audio");
        assert!(got > 0, "{tag} audio zero samples");
        let peak = pcm[..got * 2]
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        assert!(peak > 0.05, "{tag} silent audio peak={peak}");

        let _ = fs::remove_file(&out);
    }

    // A float32 project draws its frames on an Rgba32Float canvas through the float32 passes, and says so.
    let float32 = Project::parse(&sample_project_json(12).replace(
        r#""fps": 30 }"#,
        r#""fps": 30, "workingFormat": "float32" }"#,
    ))
    .expect("float32 project");
    assert_eq!(float32.working_format, WorkingFormat::Float32);
    let float32_out = std::env::temp_dir().join(format!("dcs_m10_float32_{pid}.mp4"));
    let _ = fs::remove_file(&float32_out);
    let summary = export_project_with_options(
        &gpu,
        &float32,
        files.clone(),
        0..12,
        &float32_out,
        &ExportOptions::default(),
        &AtomicBool::new(false),
        |_| {},
    )
    .expect("float32 export");
    assert_eq!(summary.frames, 12);
    assert_eq!(summary.working_format, WorkingFormat::Float32);
    let probed = editor_media::probe::probe_media(&float32_out).expect("probe float32 export");
    assert_eq!(probed.codec.as_deref(), Some("hevc"));
    let _ = fs::remove_file(&float32_out);

    let cancel_out = std::env::temp_dir().join(format!("dcs_m10_cancel_{pid}.mp4"));
    let _ = fs::remove_file(&cancel_out);
    let project_120 = Project::parse(&sample_project_json(120)).expect("project 120");
    let cancel_flag = AtomicBool::new(false);
    let opts = ExportOptions::default();
    let res = export_project_with_options(
        &gpu,
        &project_120,
        files.clone(),
        0..120,
        &cancel_out,
        &opts,
        &cancel_flag,
        |p| {
            if p.done_frames >= 6 {
                cancel_flag.store(true, Ordering::Release);
            }
        },
    );
    assert!(res.is_err(), "cancelled export must error");
    assert!(
        !cancel_out.exists(),
        "cancelled export must delete partial output file"
    );

    let soak_out = std::env::temp_dir().join(format!("dcs_m10_soak_{pid}.mp4"));
    let _ = fs::remove_file(&soak_out);
    let soak_cancel = AtomicBool::new(false);
    let soak = export_project_with_options(
        &gpu,
        &project_120,
        files,
        0..120,
        &soak_out,
        &opts,
        &soak_cancel,
        |_| {},
    )
    .expect("120-frame soak");
    assert_eq!(soak.frames, 120);
    assert!(soak.bytes > 0);
    let _ = fs::remove_file(&soak_out);
    let _ = fs::remove_file(&wav_path);

    assert_eq!(editor_gpu::interop::live_leases(), 0);
}
