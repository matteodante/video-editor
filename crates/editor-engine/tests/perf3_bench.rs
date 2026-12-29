#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(any(target_os = "macos", windows))]
mod bench {
    use editor_core::audio::{AudioClip, AudioPlan, AudioTransition, Fade};
    use editor_core::project::RenderProject;
    use editor_core::time::Rate;
    use editor_engine::audio_mixer::{AUDIO_MIX_RATE, AudioMixer, BLOCK_FRAMES};
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_options,
        export_project_with_options, sequence_audio_sidecar_path, sequence_frame_path,
    };
    use editor_engine::proxy::{ProxyOptions, generate_proxy};
    use editor_engine::video::{PrefetchLayer, Videos};
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use editor_media::encode::decode_video_frame_rgba;
    use editor_types::AlphaMode;
    use serde_json::json;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    fn median(mut xs: Vec<f64>) -> (f64, f64, f64) {
        xs.sort_by(f64::total_cmp);
        (xs[xs.len() / 2], xs[0], *xs.last().unwrap())
    }

    fn video_project(
        video_path: &Path,
        width: u32,
        height: u32,
        frames: i64,
        reversed: bool,
        with_audio: bool,
        with_effect: bool,
    ) -> (RenderProject, HashMap<String, PathBuf>) {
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
        let effects = if with_effect {
            json!([
                {
                    "id": "fx1",
                    "enabled": true,
                    "effect": {
                        "type": "gpu-effect",
                        "gpuEffectType": "gpu-contrast",
                        "params": { "amount": 1.15 }
                    }
                }
            ])
        } else {
            json!([])
        };
        let mut items = vec![json!({
            "id": "clip-v1",
            "type": "video",
            "trackId": "v1",
            "from": 0,
            "durationInFrames": frames,
            "label": "Bench Video",
            "mediaId": "vid0",
            "src": video_path.to_string_lossy().into_owned(),
            "sourceStart": 0,
            "sourceDuration": frames,
            "sourceFps": 30,
            "speed": 1.0,
            "isReversed": reversed,
            "effects": effects,
            "transform": {
                "x": 0.0,
                "y": 0.0,
                "width": width as f64,
                "height": height as f64,
                "rotation": 0.0,
                "opacity": 1.0
            }
        })];
        if with_audio {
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
                "id": "clip-a1",
                "type": "audio",
                "trackId": "a1",
                "from": 0,
                "durationInFrames": frames,
                "label": "Bench Audio",
                "mediaId": "vid0",
                "src": video_path.to_string_lossy().into_owned(),
                "sourceStart": 0,
                "sourceDuration": frames,
                "sourceFps": 30,
                "speed": 1.0,
                "isReversed": reversed,
                "volume": 0.0
            }));
        }
        let doc = json!({
            "schemaVersion": "2.1",
            "id": "perf3-bench",
            "name": "Perf3 Bench",
            "metadata": {
                "width": width,
                "height": height,
                "fps": 30,
                "backgroundColor": "#000000"
            },
            "media": { "vid0": video_path.to_string_lossy().into_owned() },
            "timeline": {
                "tracks": tracks,
                "items": items,
                "transitions": [],
                "keyframes": [],
                "compositions": [],
                "markers": []
            }
        })
        .to_string();
        let proj = RenderProject::parse(&doc).expect("parse bench project");
        let files = HashMap::from([("vid0".to_string(), video_path.to_path_buf())]);
        (proj, files)
    }

    fn save_f32_ref(path: &Path, data: &[f32]) {
        let mut bytes = Vec::with_capacity(data.len() * 4);
        for &v in data {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, bytes).expect("write ref");
    }

    fn compare_f32_ref(path: &Path, data: &[f32]) -> (f64, f64, f64, f64) {
        let raw = std::fs::read(path).expect("read ref");
        assert_eq!(raw.len(), data.len() * 4, "ref length mismatch");
        let mut max_diff = 0.0f64;
        let mut y_max_diff = 0.0f64;
        let mut mae = 0.0f64;
        let mut mse = 0.0f64;
        let mut ref_f32 = Vec::with_capacity(data.len());
        for chunk in raw.as_chunks::<4>().0 {
            ref_f32.push(f32::from_le_bytes(*chunk));
        }
        for (pa, pb) in ref_f32
            .as_chunks::<4>()
            .0
            .iter()
            .zip(data.as_chunks::<4>().0.iter())
        {
            let ya =
                0.2126 * f64::from(pa[0]) + 0.7152 * f64::from(pa[1]) + 0.0722 * f64::from(pa[2]);
            let yb =
                0.2126 * f64::from(pb[0]) + 0.7152 * f64::from(pb[1]) + 0.0722 * f64::from(pb[2]);
            y_max_diff = y_max_diff.max((ya - yb).abs());
            for ch in 0..4 {
                let d = (f64::from(pa[ch]) - f64::from(pb[ch])).abs();
                if d > max_diff {
                    max_diff = d;
                }
                mae += d;
                mse += d * d;
            }
        }
        mae /= data.len().max(1) as f64;
        mse /= data.len().max(1) as f64;
        let psnr = if mse == 0.0 {
            999.0
        } else {
            10.0 * (1.0 / mse).log10()
        };
        (max_diff, y_max_diff, mae, psnr)
    }

    #[test]
    #[ignore = "PERF-3.2 non-HW / image-sequence export benchmark"]
    fn perf3_p32_export_bench() {
        let dir = Path::new("/tmp/perf3-bench");
        let src = dir.join("cfr_30s_1080p.mp4");
        let out_dir = dir.join("out_p32");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();
        let ref_dir = dir.join("refs_p32");
        let save_refs = std::env::var("PERF3_SAVE_REFS").as_deref() == Ok("1");
        if save_refs {
            std::fs::create_dir_all(&ref_dir).unwrap();
        }

        let gpu = Gpu::shared(false).expect("GPU");
        let cancel = AtomicBool::new(false);
        let (proj, files) = video_project(&src, 1920, 1080, 60, false, true, false);

        for (tag, codec, audio_codec, alpha_mode, frames, ext) in [
            (
                "av1",
                ExportCodec::Av1,
                ExportAudioCodec::None,
                AlphaMode::None,
                45,
                "mp4",
            ),
            (
                "dnxhr_hq",
                ExportCodec::DnxHrHq,
                ExportAudioCodec::None,
                AlphaMode::None,
                60,
                "mov",
            ),
            (
                "dnxhr_hqx",
                ExportCodec::DnxHrHqx,
                ExportAudioCodec::None,
                AlphaMode::None,
                60,
                "mov",
            ),
            (
                "prores4444",
                ExportCodec::ProRes4444,
                ExportAudioCodec::None,
                AlphaMode::Straight,
                60,
                "mov",
            ),
            (
                "png8_seq",
                ExportCodec::PngSequence8,
                ExportAudioCodec::PcmS24Le,
                AlphaMode::Straight,
                30,
                "png",
            ),
            (
                "exr16_seq",
                ExportCodec::OpenExrSequence16f,
                ExportAudioCodec::PcmS24Le,
                AlphaMode::Straight,
                20,
                "exr",
            ),
        ] {
            let opts = ExportOptions {
                codec,
                audio_codec,
                bit_rate: Some(8_000_000),
                ..Default::default()
            };
            let mut times = Vec::new();
            let mut last_path = PathBuf::new();
            for run in 0..3 {
                let p = if codec.is_image_sequence() {
                    out_dir.join(format!("{tag}_r{run}"))
                } else {
                    out_dir.join(format!("{tag}_r{run}.{ext}"))
                };
                let _ = std::fs::remove_dir_all(&p);
                let _ = std::fs::remove_file(&p);
                let t0 = Instant::now();
                let sum = export_project_with_alpha_options(
                    &gpu,
                    &proj,
                    files.clone(),
                    0..frames,
                    &p,
                    &opts,
                    alpha_mode,
                    &cancel,
                    |_| {},
                )
                .unwrap_or_else(|e| panic!("{tag} failed: {e}"));
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(sum.frames, frames as usize);
                last_path = p;
            }
            let (med, lo, hi) = median(times);
            let fps = (frames as f64) / (med / 1000.0);
            let ref_file = ref_dir.join(format!("{tag}_f10.f32"));
            let parity_str = if !codec.is_image_sequence() {
                let dec = decode_video_frame_rgba(&last_path, 10).expect("decode f10");
                if save_refs {
                    save_f32_ref(&ref_file, &dec.rgba);
                    "saved-ref".to_string()
                } else if ref_file.is_file() {
                    let (md, ym, mae, psnr) = compare_f32_ref(&ref_file, &dec.rgba);
                    format!("max_diff={md:.4} y_max={ym:.4} mae={mae:.5} psnr={psnr:.2}dB")
                } else {
                    "no-ref".to_string()
                }
            } else if codec == ExportCodec::PngSequence8 {
                let f10 = sequence_frame_path(&last_path, 10, "png");
                let file = std::fs::File::open(&f10).unwrap();
                let mut reader = png::Decoder::new(std::io::BufReader::new(file))
                    .read_info()
                    .unwrap();
                let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
                reader.next_frame(&mut buf).unwrap();
                let floats: Vec<f32> = buf.iter().map(|&b| f32::from(b) / 255.0).collect();
                let wav = sequence_audio_sidecar_path(&last_path, "png");
                assert!(wav.is_file(), "png WAV sidecar missing");
                let wav_len = std::fs::metadata(&wav).unwrap().len();
                if save_refs {
                    save_f32_ref(&ref_file, &floats);
                    format!("saved-ref wav={wav_len}B")
                } else if ref_file.is_file() {
                    let (md, ym, mae, psnr) = compare_f32_ref(&ref_file, &floats);
                    format!(
                        "max_diff={md:.4} y_max={ym:.4} mae={mae:.5} psnr={psnr:.2}dB wav={wav_len}B"
                    )
                } else {
                    format!("wav={wav_len}B")
                }
            } else {
                let f10 = sequence_frame_path(&last_path, 10, "exr");
                let img = exr::prelude::read_first_rgba_layer_from_file(
                    &f10,
                    |res, _| vec![0.0f32; res.width() * res.height() * 4],
                    |pixels, pos, (r, g, b, a): (f32, f32, f32, f32)| {
                        let i = (pos.y() * 1920 + pos.x()) * 4;
                        pixels[i] = r;
                        pixels[i + 1] = g;
                        pixels[i + 2] = b;
                        pixels[i + 3] = a;
                    },
                )
                .unwrap();
                let wav = sequence_audio_sidecar_path(&last_path, "exr");
                let wav_len = std::fs::metadata(&wav).unwrap().len();
                if save_refs {
                    save_f32_ref(&ref_file, &img.layer_data.channel_data.pixels);
                    format!("saved-ref wav={wav_len}B")
                } else if ref_file.is_file() {
                    let (md, ym, mae, psnr) =
                        compare_f32_ref(&ref_file, &img.layer_data.channel_data.pixels);
                    format!(
                        "max_diff={md:.4} y_max={ym:.4} mae={mae:.5} psnr={psnr:.2}dB wav={wav_len}B"
                    )
                } else {
                    format!("wav={wav_len}B")
                }
            };
            println!(
                "[P3.2 {tag}] {frames}f 1080p: med={med:.1}ms ({fps:.1} fps, min={lo:.1} max={hi:.1}) | {parity_str}"
            );
        }
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[test]
    #[ignore = "PERF-3.3 macOS HW export and pipelined generate_proxy benchmark"]
    fn perf3_p33_hw_export_and_proxy_bench() {
        let dir = Path::new("/tmp/perf3-bench");
        let src_1080 = dir.join("cfr_30s_1080p.mp4");
        let src_4k = dir.join("cfr_4s_4k.mp4");
        let out_dir = dir.join("out_p33");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();

        let gpu = Gpu::shared(false).expect("GPU");
        let cancel = AtomicBool::new(false);
        let (proj, files) = video_project(&src_1080, 1920, 1080, 120, false, true, true);
        let opts = ExportOptions {
            codec: ExportCodec::HevcMain10,
            audio_codec: ExportAudioCodec::Aac,
            ..Default::default()
        };
        // Warmup
        let warm = out_dir.join("hw_warm.mp4");
        let _ = export_project_with_options(
            &gpu,
            &proj,
            files.clone(),
            0..30,
            &warm,
            &opts,
            &cancel,
            |_| {},
        )
        .expect("hw warm");
        let _ = std::fs::remove_file(&warm);

        let mut hw_times = Vec::new();
        for run in 0..3 {
            let p = out_dir.join(format!("hw_r{run}.mp4"));
            let _ = std::fs::remove_file(&p);
            let t0 = Instant::now();
            let sum = export_project_with_options(
                &gpu,
                &proj,
                files.clone(),
                0..120,
                &p,
                &opts,
                &cancel,
                |_| {},
            )
            .expect("hw export");
            hw_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(sum.frames, 120);
            let _ = std::fs::remove_file(&p);
        }
        let (med, lo, hi) = median(hw_times);
        println!(
            "[P3.3 hw_export] 120f 1080p HEVC+effect: med={med:.1}ms ({:.1} fps, min={lo:.1} max={hi:.1})",
            120.0 / (med / 1000.0)
        );

        let mut proxy_times = Vec::new();
        for run in 0..3 {
            let p = out_dir.join(format!("proxy_r{run}.mp4"));
            let _ = std::fs::remove_file(&p);
            let t0 = Instant::now();
            let sum = generate_proxy(&src_4k, &p, &ProxyOptions::default(), &cancel, |_| {})
                .expect("generate_proxy");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            proxy_times.push(ms);
            assert_eq!(sum.frames, 120);
            let _ = std::fs::remove_file(&p);
        }
        let (med, lo, hi) = median(proxy_times.clone());
        println!(
            "[P3.3 generate_proxy] 120f 4K->720p: runs={proxy_times:?} med={med:.1}ms ({:.1} fps, min={lo:.1} max={hi:.1}) live_leases={}",
            120.0 / (med / 1000.0),
            editor_gpu::interop::live_leases()
        );
        let _ = std::fs::remove_dir_all(&out_dir);
    }

    #[test]
    #[ignore = "PERF-3.4 reverse GOP playback/export and AudioMixer benchmark"]
    fn perf3_p34_reverse_and_audio_bench() {
        let dir = Path::new("/tmp/perf3-bench");
        let src_1080 = dir.join("cfr_30s_1080p.mp4");
        let wav_10s = dir.join("tone_10s.wav");
        let out_dir = dir.join("out_p34");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();

        let gpu = Gpu::shared(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");

        // 1. Reverse playback through prefetch_layers + frame (mirrors ProjectMaker::render_cancelable!)
        let mut rev_pb_times = Vec::new();
        let mut last_seeks = 0usize;
        let mut last_hits = 0usize;
        for _ in 0..3 {
            let videos = Videos::new(
                &gpu.device,
                &gpu.queue,
                &importer,
                HashMap::from([("m0".to_string(), src_1080.clone())]),
            )
            .with_frame_cache_bytes(128 * 1024 * 1024);
            let t0 = Instant::now();
            for f in (31..=90).rev() {
                let ts = f as f64 / 30.0;
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                let layers = [PrefetchLayer {
                    layer_id: "clip-v1".to_string(),
                    cache_key: "m0".to_string(),
                    path: src_1080.clone(),
                    seconds: ts,
                }];
                let _ = videos.prefetch_layers(&mut enc, &layers, &|| false);
                let vf = videos
                    .frame(&mut enc, "clip-v1", "m0", ts)
                    .expect("rev frame");
                assert!(vf.is_some());
                gpu.queue.submit([enc.finish()]);
                videos.retire(&gpu.queue);
            }
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            rev_pb_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            last_seeks = videos.seeks();
            last_hits = videos.cache_hits();
        }
        let (med, lo, hi) = median(rev_pb_times);
        println!(
            "[P3.4 reverse_playback] 60f 1080p backward via prefetch+frame: med={med:.1}ms (min={lo:.1} max={hi:.1}) seeks={last_seeks} cache_hits={last_hits}"
        );

        // 2. Reverse export (60f 1080p reversed clip -> HEVC)
        let (rev_proj, rev_files) = video_project(&src_1080, 1920, 1080, 60, true, false, false);
        assert!(
            rev_proj.timeline.layers().iter().any(|l| matches!(
                &l.content,
                editor_core::project::Content::Video { clip, .. } if clip.timing.reversed
            )),
            "rev_proj must parse isReversed=true"
        );
        for (label, rev_bytes) in [
            ("off_baseline", 0usize),
            ("on_compact_nv12", 128 * 1024 * 1024),
        ] {
            let mut times = Vec::new();
            let mut seeks = 0usize;
            for _ in 0..3 {
                let videos = Videos::new(
                    &gpu.device,
                    &gpu.queue,
                    &importer,
                    HashMap::from([("clip".to_string(), src_1080.clone())]),
                )
                .with_frame_cache_bytes(0)
                .with_reverse_gop_cache_bytes(rev_bytes)
                .with_lookahead(false);
                let t0 = Instant::now();
                for f in (0..60).rev() {
                    let mut enc = gpu.device.create_command_encoder(&Default::default());
                    let _ = videos
                        .frame(&mut enc, "v0", "clip", f as f64 / 30.0)
                        .expect("frame");
                    gpu.queue.submit([enc.finish()]);
                    videos.retire(&gpu.queue);
                }
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
                seeks = videos.seeks();
            }
            let (med, lo, hi) = median(times);
            println!(
                "[P3.4 reverse_export_decode {label}] 60f 1080p: med={med:.1}ms (min={lo:.1} max={hi:.1}) seeks={seeks}"
            );
        }
        let cancel = AtomicBool::new(false);
        let opts = ExportOptions {
            codec: ExportCodec::HevcMain10,
            audio_codec: ExportAudioCodec::None,
            ..Default::default()
        };
        let mut rev_exp_times = Vec::new();
        for run in 0..3 {
            let p = out_dir.join(format!("rev_exp_r{run}.mp4"));
            let _ = std::fs::remove_file(&p);
            let t0 = Instant::now();
            let sum = export_project_with_options(
                &gpu,
                &rev_proj,
                rev_files.clone(),
                0..60,
                &p,
                &opts,
                &cancel,
                |_| {},
            )
            .expect("rev export");
            rev_exp_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(sum.frames, 60);
            let _ = std::fs::remove_file(&p);
        }
        let (med, lo, hi) = median(rev_exp_times);
        println!(
            "[P3.4 reverse_export] 60f 1080p reversed clip: med={med:.1}ms ({:.1} fps, min={lo:.1} max={hi:.1})",
            60.0 / (med / 1000.0)
        );

        // 3. AudioMixer: 120 transitions across 120 short clips (8s = 384k samples in 512-sample blocks)
        let rate = Rate::new(30, 1);
        let no_fade = Fade {
            frames: 0,
            curve: 0.0,
            curve_x: 0.52,
        };
        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        for i in 0..120i64 {
            clips.push(AudioClip {
                id: format!("c{i}"),
                media_id: "w0".to_string(),
                track_id: format!("t{}", i % 4),
                from: i * 2,
                duration_in_frames: 6,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: rate,
                speed: 1.0,
                volume_db: -6.0,
                volume_keyframes: Vec::new(),
                fade_in: no_fade,
                fade_out: no_fade,
                muted: false,
                pitch_semitones: 0.0,
                is_reversed: false,
                eq: None,
                ducking: None,
                strip: 0,
                channel_map: None,
            });
            if i > 0 {
                transitions.push(AudioTransition {
                    id: format!("tr{i}"),
                    left_clip_id: format!("c{}", i - 1),
                    right_clip_id: format!("c{i}"),
                    start_frame: (i * 2) as f64,
                    duration_frames: 2.0,
                });
            }
        }
        let tr_plan = std::sync::Arc::new(AudioPlan {
            fps: 30.0,
            rate,
            duration_in_frames: 250,
            master_db: 0.0,
            bus_audio_eq: None,
            clips,
            transitions,
            strips: Vec::new(),
        });
        let files_wav = HashMap::from([("w0".to_string(), wav_10s.clone())]);
        let mut tr_times = Vec::new();
        let mut tr_checksum = 0.0f64;
        for _ in 0..5 {
            let mut mixer = AudioMixer::new(tr_plan.clone(), files_wav.clone());
            mixer.set_start_ramp_enabled(false);
            let mut block = vec![0.0f32; BLOCK_FRAMES * 2];
            let t0 = Instant::now();
            let mut sum = 0.0f64;
            for b in 0..((AUDIO_MIX_RATE as usize * 8) / BLOCK_FRAMES) {
                mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
                sum += f64::from(block[0]) + f64::from(block[BLOCK_FRAMES]);
            }
            tr_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            tr_checksum = sum;
        }
        let (med, lo, hi) = median(tr_times);
        println!(
            "[P3.4 audio_transitions] 120 clips / 119 transitions (8s @ 512f): med={med:.2}ms (min={lo:.2} max={hi:.2}) checksum={tr_checksum:.6}"
        );

        // 3b. Warm steady-state AudioMixer transitions (20 clips + 120 transitions in plan, decoders warm -> 0 inline opens)
        let mut warm_clips = Vec::new();
        let mut warm_transitions = Vec::new();
        for i in 0..10i64 {
            warm_clips.push(AudioClip {
                id: format!("wc{i}"),
                media_id: "w0".to_string(),
                track_id: format!("t{}", i % 2),
                from: i * 12,
                duration_in_frames: 16,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: rate,
                speed: 1.0,
                volume_db: -6.0,
                volume_keyframes: Vec::new(),
                fade_in: no_fade,
                fade_out: no_fade,
                muted: false,
                pitch_semitones: 0.0,
                is_reversed: false,
                eq: None,
                ducking: None,
                strip: 0,
                channel_map: None,
            });
            if i > 0 {
                warm_transitions.push(AudioTransition {
                    id: format!("wtr{i}"),
                    left_clip_id: format!("wc{}", i - 1),
                    right_clip_id: format!("wc{i}"),
                    start_frame: (i * 12) as f64,
                    duration_frames: 4.0,
                });
            }
        }
        // Add 111 non-overlapping timeline transitions to mirror a full 120-transition project timeline.
        for i in 10..121i64 {
            warm_transitions.push(AudioTransition {
                id: format!("other_tr{i}"),
                left_clip_id: format!("other_l{i}"),
                right_clip_id: format!("other_r{i}"),
                start_frame: (1000 + i * 12) as f64,
                duration_frames: 4.0,
            });
        }
        let warm_plan = std::sync::Arc::new(AudioPlan {
            fps: 30.0,
            rate,
            duration_in_frames: 130,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: warm_clips,
            transitions: warm_transitions,
            strips: Vec::new(),
        });
        let mut warm_mixer = AudioMixer::new(warm_plan, files_wav.clone());
        warm_mixer.set_start_ramp_enabled(false);
        let mut block = vec![0.0f32; BLOCK_FRAMES * 2];
        for b in 0..((AUDIO_MIX_RATE as usize * 4) / BLOCK_FRAMES) {
            warm_mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
        }
        let opens_before = warm_mixer.inline_opens();
        let mut warm_times = Vec::new();
        for _ in 0..5 {
            warm_mixer.seek(0);
            let t0 = Instant::now();
            for b in 0..((AUDIO_MIX_RATE as usize * 4) / BLOCK_FRAMES) {
                warm_mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
            }
            warm_times.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let (wmed, wlo, whi) = median(warm_times);
        println!(
            "[P3.4 audio_transitions_warm] 10 active clips / 120 plan transitions (4s @ 512f, inline_opens={}): med={wmed:.2}ms (min={wlo:.2} max={whi:.2})",
            warm_mixer.inline_opens() - opens_before
        );

        // 4. AudioMixer: Reversed AAC audio (5s of cfr_30s_1080p.mp4 in 512-sample blocks)
        let rev_audio_plan = std::sync::Arc::new(AudioPlan {
            fps: 30.0,
            rate,
            duration_in_frames: 150,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: vec![AudioClip {
                id: "rev0".to_string(),
                media_id: "m0".to_string(),
                track_id: "t0".to_string(),
                from: 0,
                duration_in_frames: 150,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: rate,
                speed: 1.0,
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                fade_in: no_fade,
                fade_out: no_fade,
                muted: false,
                pitch_semitones: 0.0,
                is_reversed: true,
                eq: None,
                ducking: None,
                strip: 0,
                channel_map: None,
            }],
            transitions: Vec::new(),
            strips: Vec::new(),
        });
        let files_aac = HashMap::from([("m0".to_string(), src_1080.clone())]);
        let mut rev_a_times = Vec::new();
        let mut rev_a_checksum = 0.0f64;
        for _ in 0..5 {
            let mut mixer = AudioMixer::new(rev_audio_plan.clone(), files_aac.clone());
            mixer.set_start_ramp_enabled(false);
            let mut block = vec![0.0f32; BLOCK_FRAMES * 2];
            let t0 = Instant::now();
            let mut sum = 0.0f64;
            for b in 0..((AUDIO_MIX_RATE as usize * 5) / BLOCK_FRAMES) {
                mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
                for &s in &block {
                    sum += f64::from(s);
                }
            }
            rev_a_times.push(t0.elapsed().as_secs_f64() * 1000.0);
            rev_a_checksum = sum;
        }
        let (med, lo, hi) = median(rev_a_times);
        println!(
            "[P3.4 audio_reversed_aac] 5s reversed AAC @ 512f blocks: med={med:.2}ms (min={lo:.2} max={hi:.2}) checksum={rev_a_checksum:.6}"
        );

        let _ = std::fs::remove_dir_all(&out_dir);
    }
}
