#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end GPU alpha delivery, DNxHR, AV1, OpenEXR/PNG sequence, and persistent RenderQueue tests.

#[cfg(any(target_os = "macos", windows))]
mod suite {
    use editor_core::project::RenderProject;
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_options,
        export_project_with_options, sequence_audio_sidecar_path, sequence_frame_path,
    };
    use editor_engine::render_queue::{RenderQueue, RenderQueueJobSpec};
    use editor_gpu::device::Gpu;
    use editor_media::encode::decode_video_frame_rgba;
    use editor_media::probe::probe_media;
    use editor_types::AlphaMode;
    use serde_json::json;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    const W: u32 = 256;
    const H: u32 = 144;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "editor-alpha-delivery-{tag}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Writes a 256x144 straight-alpha RGBA PNG containing a 50%-alpha coral square
    /// (`[0.90, 0.35, 0.20, 0.50]`) centered over a fully transparent background (`[0, 0, 0, 0]`).
    fn write_alpha_square_png(path: &Path) {
        let mut pixels = vec![0u8; (W * H * 4) as usize];
        let (x0, x1) = (W / 4, 3 * W / 4);
        let (y0, y1) = (H / 4, 3 * H / 4);
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = ((y * W + x) * 4) as usize;
                pixels[idx] = (0.90f32 * 255.0).round() as u8; // 230
                pixels[idx + 1] = (0.35f32 * 255.0).round() as u8; // 89
                pixels[idx + 2] = (0.20f32 * 255.0).round() as u8; // 51
                pixels[idx + 3] = (0.50f32 * 255.0).round() as u8; // 128
            }
        }
        let file = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W, H);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }

    /// Writes a 256x144 opaque 4-bar test PNG (red, green, blue, yellow) for DNxHR / AV1 checks.
    fn write_color_bars_png(path: &Path) {
        let bars: [[u8; 3]; 4] = [[220, 40, 40], [40, 205, 50], [40, 80, 230], [220, 205, 50]];
        let mut pixels = vec![0u8; (W * H * 4) as usize];
        for y in 0..H {
            for x in 0..W {
                let b = ((x as usize * 4) / W as usize).min(3);
                let idx = ((y * W + x) * 4) as usize;
                pixels[idx] = bars[b][0];
                pixels[idx + 1] = bars[b][1];
                pixels[idx + 2] = bars[b][2];
                pixels[idx + 3] = 255;
            }
        }
        let file = std::fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W, H);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }

    fn write_stereo_wav(path: &Path, sample_rate: u32, seconds: f32) {
        use std::io::Write;
        let frames = (sample_rate as f32 * seconds).round() as usize;
        let data_bytes = (frames * 2 * 2) as u32;
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
        f.write_all(b"WAVE").unwrap();
        f.write_all(b"fmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&sample_rate.to_le_bytes()).unwrap();
        f.write_all(&(sample_rate * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        for i in 0..frames {
            let t = i as f32 / sample_rate as f32;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 0.25 * 32767.0) as i16;
            f.write_all(&s.to_le_bytes()).unwrap();
            f.write_all(&s.to_le_bytes()).unwrap();
        }
    }

    fn image_project_json(image_path: &Path, audio_path: Option<&Path>, frames: i64) -> String {
        let mut media = serde_json::Map::new();
        media.insert(
            "img0".to_string(),
            json!(image_path.to_string_lossy().into_owned()),
        );
        let mut tracks = vec![json!({
            "id": "v1",
            "name": "Video 1",
            "kind": "video",
            "order": 0,
            "height": 64,
            "locked": false,
            "syncLock": true,
            "visible": true,
            "muted": false,
            "solo": false,
            "volume": 0,
            "items": []
        })];
        let mut items = vec![json!({
            "id": "layer-img",
            "type": "image",
            "trackId": "v1",
            "from": 0,
            "durationInFrames": frames,
            "label": "Alpha Plate",
            "mediaId": "img0",
            "src": image_path.to_string_lossy().into_owned(),
            "transform": {
                "x": 0.0,
                "y": 0.0,
                "width": W as f64,
                "height": H as f64,
                "rotation": 0.0,
                "opacity": 1.0
            }
        })];
        if let Some(wav) = audio_path {
            media.insert(
                "aud0".to_string(),
                json!(wav.to_string_lossy().into_owned()),
            );
            tracks.push(json!({
                "id": "a1",
                "name": "Audio 1",
                "kind": "audio",
                "order": 1,
                "height": 48,
                "locked": false,
                "syncLock": true,
                "visible": true,
                "muted": false,
                "solo": false,
                "volume": 0,
                "items": []
            }));
            items.push(json!({
                "id": "layer-aud",
                "type": "audio",
                "trackId": "a1",
                "from": 0,
                "durationInFrames": frames,
                "label": "Tone",
                "mediaId": "aud0",
                "src": wav.to_string_lossy().into_owned(),
                "sourceStart": 0,
                "sourceDuration": frames,
                "sourceFps": 30,
                "speed": 1.0,
                "volume": 0.0
            }));
        }
        json!({
            "schemaVersion": "2.1",
            "id": "alpha-delivery-test",
            "name": "Alpha Delivery Test",
            "metadata": {
                "width": W,
                "height": H,
                "fps": 30,
                "backgroundColor": "#000000"
            },
            "media": media,
            "timeline": {
                "tracks": tracks,
                "items": items,
                "transitions": [],
                "keyframes": [],
                "compositions": [],
                "markers": []
            }
        })
        .to_string()
    }

    fn read_exr_rgba(path: &Path) -> (u32, u32, Vec<[f32; 4]>) {
        let image = exr::prelude::read_first_rgba_layer_from_file(
            path,
            |res, _| vec![[0.0f32; 4]; res.width() * res.height()],
            |pixels, pos, (r, g, b, a): (f32, f32, f32, f32)| {
                let w = W as usize;
                pixels[pos.y() * w + pos.x()] = [r, g, b, a];
            },
        )
        .unwrap();
        let size = image.layer_data.size;
        (
            size.width() as u32,
            size.height() as u32,
            image.layer_data.channel_data.pixels,
        )
    }

    fn read_png_rgba(path: &Path) -> (u32, u32, png::BitDepth, Vec<[f32; 4]>) {
        let file = std::fs::File::open(path).unwrap();
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let pixels = (info.width * info.height) as usize;
        let mut out = Vec::with_capacity(pixels);
        match info.bit_depth {
            png::BitDepth::Eight => {
                for px in buf[..pixels * 4].as_chunks::<4>().0 {
                    out.push([
                        f32::from(px[0]) / 255.0,
                        f32::from(px[1]) / 255.0,
                        f32::from(px[2]) / 255.0,
                        f32::from(px[3]) / 255.0,
                    ]);
                }
            }
            png::BitDepth::Sixteen => {
                for px in buf[..pixels * 8].as_chunks::<8>().0 {
                    let ch = |i: usize| f32::from(u16::from_be_bytes([px[i], px[i + 1]])) / 65535.0;
                    out.push([ch(0), ch(2), ch(4), ch(6)]);
                }
            }
            other => panic!("unexpected PNG bit depth {other:?}"),
        }
        (info.width, info.height, info.bit_depth, out)
    }

    fn assert_straight_alpha_parity(
        tag: &str,
        sample: impl Fn(u32, u32) -> [f32; 4],
        rgb_tol: f32,
        a_tol: f32,
    ) {
        let center = sample(W / 2, H / 2);
        assert!(
            (center[0] - 0.90).abs() <= rgb_tol
                && (center[1] - 0.35).abs() <= rgb_tol
                && (center[2] - 0.20).abs() <= rgb_tol
                && (center[3] - 0.50).abs() <= a_tol,
            "{tag}: center pixel mismatch (expected straight [0.90, 0.35, 0.20, 0.50], got {center:?})"
        );
        // Edge pixel inside the semi-transparent square: must NOT suffer black-matte haloing.
        let edge = sample(W / 4 + 2, H / 2);
        assert!(
            (edge[0] - 0.90).abs() <= rgb_tol + 0.03 && (edge[3] - 0.50).abs() <= a_tol + 0.03,
            "{tag}: edge pixel halo detected: {edge:?}"
        );
        // Transparent background pixel must stay alpha=0.
        let bg = sample(4, 4);
        assert!(bg[3] <= 0.03, "{tag}: background not transparent: {bg:?}");
    }

    #[test]
    fn alpha_video_and_image_sequences_preserve_straight_and_premultiplied_alpha() {
        let tmp = TempDir::new("alpha-parity");
        let img = tmp.path().join("alpha-square.png");
        let wav = tmp.path().join("tone.wav");
        write_alpha_square_png(&img);
        write_stereo_wav(&wav, 48_000, 0.5);

        let proj_json = image_project_json(&img, Some(&wav), 6);
        let project = RenderProject::parse(&proj_json).unwrap();
        let files: HashMap<String, PathBuf> = [
            ("img0".to_string(), img.clone()),
            ("aud0".to_string(), wav.clone()),
        ]
        .into_iter()
        .collect();
        let gpu = Gpu::new(false).expect("GPU");
        let cancel = AtomicBool::new(false);

        // 1. ProRes 4444 (.mov) straight alpha
        let prores_out = tmp.path().join("plate_4444.mov");
        let prores_opts = ExportOptions {
            codec: ExportCodec::ProRes4444,
            audio_codec: ExportAudioCodec::PcmS24Le,
            ..Default::default()
        };
        let prores_sum = export_project_with_alpha_options(
            &gpu,
            &project,
            files.clone(),
            0..4,
            &prores_out,
            &prores_opts,
            AlphaMode::Straight,
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(prores_sum.frames, 4);
        assert!(prores_sum.bytes > 0);
        let prores_dec = decode_video_frame_rgba(&prores_out, 1).unwrap();
        assert!(prores_dec.has_alpha, "ProRes 4444 must decode with alpha");
        assert_straight_alpha_parity(
            "ProRes4444",
            |x, y| {
                let i = ((y * W + x) * 4) as usize;
                [
                    prores_dec.rgba[i],
                    prores_dec.rgba[i + 1],
                    prores_dec.rgba[i + 2],
                    prores_dec.rgba[i + 3],
                ]
            },
            0.07,
            0.05,
        );

        // 2. WebM VP9 Alpha (.webm) + Opus audio
        let webm_out = tmp.path().join("plate_vp9.webm");
        let webm_opts = ExportOptions {
            codec: ExportCodec::WebmVp9Alpha,
            audio_codec: ExportAudioCodec::Opus,
            bit_rate: Some(4_000_000),
            ..Default::default()
        };
        let webm_sum = export_project_with_alpha_options(
            &gpu,
            &project,
            files.clone(),
            0..4,
            &webm_out,
            &webm_opts,
            AlphaMode::Straight,
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(webm_sum.frames, 4);
        assert!(webm_sum.bytes > 0);
        assert!(webm_sum.audio_samples > 0);
        let webm_dec = decode_video_frame_rgba(&webm_out, 1).unwrap();
        assert!(webm_dec.has_alpha, "WebM VP9 alpha must decode with alpha");
        assert_straight_alpha_parity(
            "WebmVp9Alpha",
            |x, y| {
                let i = ((y * W + x) * 4) as usize;
                [
                    webm_dec.rgba[i],
                    webm_dec.rgba[i + 1],
                    webm_dec.rgba[i + 2],
                    webm_dec.rgba[i + 3],
                ]
            },
            0.09,
            0.06,
        );

        // 3. OpenEXR 16f sequence (straight alpha + WAV sidecar)
        let exr16_dir = tmp.path().join("exr16_seq");
        let exr16_opts = ExportOptions {
            codec: ExportCodec::OpenExrSequence16f,
            audio_codec: ExportAudioCodec::PcmS24Le,
            ..Default::default()
        };
        let exr16_sum = export_project_with_alpha_options(
            &gpu,
            &project,
            files.clone(),
            0..3,
            &exr16_dir,
            &exr16_opts,
            AlphaMode::Straight,
            &cancel,
            |_| {},
        )
        .unwrap();
        assert_eq!(exr16_sum.frames, 3);
        let exr16_f1 = sequence_frame_path(&exr16_dir, 1, "exr");
        let (ew, eh, exr16_px) = read_exr_rgba(&exr16_f1);
        assert_eq!((ew, eh), (W, H));
        assert_straight_alpha_parity(
            "OpenEXR 16f",
            |x, y| exr16_px[(y * W + x) as usize],
            0.02,
            0.02,
        );
        let sidecar = sequence_audio_sidecar_path(&exr16_dir, "exr");
        assert!(sidecar.is_file(), "EXR sequence WAV sidecar missing");
        assert_eq!(&std::fs::read(&sidecar).unwrap()[0..4], b"RIFF");

        // 4. OpenEXR 32f sequence (premultiplied alpha)
        let exr32_dir = tmp.path().join("exr32_seq");
        let exr32_opts = ExportOptions {
            codec: ExportCodec::OpenExrSequence32f,
            audio_codec: ExportAudioCodec::None,
            ..Default::default()
        };
        export_project_with_alpha_options(
            &gpu,
            &project,
            files.clone(),
            0..2,
            &exr32_dir,
            &exr32_opts,
            AlphaMode::Premultiplied,
            &cancel,
            |_| {},
        )
        .unwrap();
        let exr32_f0 = sequence_frame_path(&exr32_dir, 0, "exr");
        let (_, _, exr32_px) = read_exr_rgba(&exr32_f0);
        let premul = exr32_px[(H / 2 * W + W / 2) as usize];
        // Premultiplied RGB = straight * 0.5 => [0.45, 0.175, 0.10, 0.50]
        assert!(
            (premul[0] - 0.45).abs() < 0.02
                && (premul[1] - 0.175).abs() < 0.02
                && (premul[2] - 0.10).abs() < 0.02
                && (premul[3] - 0.50).abs() < 0.02,
            "OpenEXR 32f premultiplied mismatch: {premul:?}"
        );

        // 5. PNG 8-bit and 16-bit sequences (straight alpha)
        for (tag, codec, expected_depth) in [
            ("png8", ExportCodec::PngSequence8, png::BitDepth::Eight),
            ("png16", ExportCodec::PngSequence16, png::BitDepth::Sixteen),
        ] {
            let dir = tmp.path().join(format!("{tag}_seq"));
            let opts = ExportOptions {
                codec,
                audio_codec: ExportAudioCodec::None,
                ..Default::default()
            };
            export_project_with_alpha_options(
                &gpu,
                &project,
                files.clone(),
                0..2,
                &dir,
                &opts,
                AlphaMode::Straight,
                &cancel,
                |_| {},
            )
            .unwrap();
            let frame0 = sequence_frame_path(&dir, 0, "png");
            let (pw, ph, depth, px) = read_png_rgba(&frame0);
            assert_eq!((pw, ph), (W, H));
            assert_eq!(depth, expected_depth);
            assert_straight_alpha_parity(tag, |x, y| px[(y * W + x) as usize], 0.02, 0.02);
        }
    }

    #[test]
    fn dnxhr_and_av1_gpu_export_roundtrip() {
        let tmp = TempDir::new("dnxhr-av1");
        let img = tmp.path().join("bars.png");
        write_color_bars_png(&img);
        let proj_json = image_project_json(&img, None, 6);
        let project = RenderProject::parse(&proj_json).unwrap();
        let files: HashMap<String, PathBuf> =
            [("img0".to_string(), img.clone())].into_iter().collect();
        let gpu = Gpu::new(false).expect("GPU");
        let cancel = AtomicBool::new(false);

        for (tag, codec, ext) in [
            ("dnxhr_hq", ExportCodec::DnxHrHq, "mov"),
            ("dnxhr_hqx", ExportCodec::DnxHrHqx, "mov"),
            ("dnxhr_444", ExportCodec::DnxHr444, "mov"),
            ("av1", ExportCodec::Av1, "mp4"),
        ] {
            let out = tmp.path().join(format!("{tag}.{ext}"));
            let opts = ExportOptions {
                codec,
                audio_codec: ExportAudioCodec::None,
                bit_rate: Some(3_000_000),
                ..Default::default()
            };
            let summary = export_project_with_options(
                &gpu,
                &project,
                files.clone(),
                0..4,
                &out,
                &opts,
                &cancel,
                |_| {},
            )
            .unwrap_or_else(|e| panic!("export {tag}: {e}"));
            assert_eq!(summary.frames, 4);
            assert!(summary.bytes > 0);

            let probed = probe_media(&out).unwrap_or_else(|e| panic!("probe {tag}: {e}"));
            assert_eq!((probed.width, probed.height), (W, H));

            let dec =
                decode_video_frame_rgba(&out, 1).unwrap_or_else(|e| panic!("decode {tag}: {e}"));
            assert_eq!((dec.width, dec.height), (W, H));
            let red_i = ((H / 2 * W + W / 8) * 4) as usize;
            let blue_i = ((H / 2 * W + (5 * W) / 8) * 4) as usize;
            assert!(
                dec.rgba[red_i] > 0.72 && dec.rgba[red_i + 1] < 0.28,
                "{tag} red bar mismatch: {:?}",
                &dec.rgba[red_i..red_i + 4]
            );
            assert!(
                dec.rgba[blue_i + 2] > 0.75 && dec.rgba[blue_i] < 0.28,
                "{tag} blue bar mismatch: {:?}",
                &dec.rgba[blue_i..blue_i + 4]
            );
        }
    }

    #[test]
    fn persistent_render_queue_executes_real_alpha_and_exr_jobs_sequentially() {
        let tmp = TempDir::new("render-queue-e2e");
        let img = tmp.path().join("alpha-square.png");
        write_alpha_square_png(&img);
        let proj_json = image_project_json(&img, None, 4);
        let store = tmp.path().join("render-queue.json");
        let out_prores = tmp.path().join("queued_4444.mov");
        let out_exr = tmp.path().join("queued_exr");

        let queue = RenderQueue::open(&store).unwrap();
        let j1 = queue
            .enqueue(RenderQueueJobSpec {
                name: "Alpha ProRes 4444".to_string(),
                project_id: Some("proj-alpha".to_string()),
                project_fps: None,
                project_json: proj_json.clone(),
                media_files: HashMap::new(),
                out_path: out_prores.clone(),
                codec: "prores_4444".to_string(),
                audio_codec: "none".to_string(),
                alpha_mode: "straight".to_string(),
                hdr: None,
                width: Some(W),
                height: Some(H),
                bits_per_pixel: 0.25,
                bit_rate: None,
                audio_bit_rate: 192_000,
                from_frame: Some(0),
                to_frame: Some(3),
                overwrite: true,
                no_edit_list: false,
            })
            .unwrap();
        let j2 = queue
            .enqueue(RenderQueueJobSpec {
                name: "OpenEXR 16f Plate".to_string(),
                project_id: Some("proj-alpha".to_string()),
                project_fps: None,
                project_json: proj_json,
                media_files: HashMap::new(),
                out_path: out_exr.clone(),
                codec: "exr_16f".to_string(),
                audio_codec: "none".to_string(),
                alpha_mode: "straight".to_string(),
                hdr: None,
                width: Some(W),
                height: Some(H),
                bits_per_pixel: 0.25,
                bit_rate: None,
                audio_bit_rate: 192_000,
                from_frame: Some(0),
                to_frame: Some(2),
                overwrite: true,
                no_edit_list: false,
            })
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            let snap = queue.snapshot();
            if snap.jobs.iter().all(|j| j.status == "completed") {
                break;
            }
            if let Some(failed) = snap.jobs.iter().find(|j| j.status == "failed") {
                panic!("queued job {} failed: {:?}", failed.id, failed.error);
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let snap = queue.snapshot();
        assert_eq!(snap.jobs.len(), 2);
        assert_eq!(snap.jobs[0].id, j1.id);
        assert_eq!(snap.jobs[0].status, "completed");
        assert_eq!(snap.jobs[1].id, j2.id);
        assert_eq!(snap.jobs[1].status, "completed");
        assert!(out_prores.is_file());
        assert!(sequence_frame_path(&out_exr, 0, "exr").is_file());
        assert!(sequence_frame_path(&out_exr, 1, "exr").is_file());
        queue.shutdown();
        drop(queue);

        // Reload persisted render-queue.json and confirm both completed records survived restart.
        let reloaded = RenderQueue::open(&store).unwrap();
        let snap2 = reloaded.snapshot();
        assert_eq!(snap2.jobs.len(), 2);
        assert_eq!(snap2.jobs[0].status, "completed");
        assert_eq!(snap2.jobs[1].status, "completed");
        reloaded.shutdown();
    }
}
