#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wave PERF-4 Engine parity & pooling tests (`P4.3a` streaming tracker bit-exact parity vs
//! materialized `decode_video_luma_span`, and `P4.3b` pooled OFX/WASM staging & conversion parity).

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::track::{PlanarTrackConfig, PointTrackConfig, TrackDirection};
use editor_engine::kits::Effects;
use editor_engine::render_graph::{PersistentScenePasses, Scene3dViewOptions};
use editor_engine::scene::{FrameDrawer, place};
use editor_engine::tracker::{
    GrayFrame, decode_video_luma_span, track_mask_sequence, track_mask_video,
    track_planar_sequence, track_planar_video, track_point_sequence, track_point_video,
};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::working::WorkingFormat;
use editor_media::decode::SoftwareDecoder;
use editor_plugins::BUILTIN_WASM_TINT_GAIN_ID;
use editor_types::layer::PathVertex;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn p4_3a_sequential_cursor_matches_frame_at_bit_identically_on_cfr_and_vfr() {
    for fixture in ["testsrc2-256x144-30fps.mp4", "testsrc2-256x144-vfr.mp4"] {
        let path = fixture_path(fixture);
        let start = 0i64;
        let end = 29i64;
        let seq = decode_video_luma_span(&path, start, end).expect("sequential decode");

        let mut decoder = SoftwareDecoder::open(&path).expect("open decoder");
        let fps = decoder
            .info()
            .frame_rate
            .map(editor_types::Rational::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(30.0);
        let mut expected = Vec::new();
        for f in start..=end {
            let t = (f.max(0) as f64) / fps;
            let Some(mem) = decoder.frame_at(t).expect("frame_at") else {
                break;
            };
            expected.push(GrayFrame::from_memory_frame(&mem).expect("gray"));
        }

        assert_eq!(seq.len(), expected.len(), "{fixture} frame count mismatch");
        for (i, (a, b)) in seq.iter().zip(&expected).enumerate() {
            assert_eq!((a.width, a.height), (b.width, b.height));
            assert_eq!(a.data, b.data, "{fixture} frame {i} luma diverged");
        }
    }
}

#[test]
fn p4_3a_streaming_video_trackers_are_bit_identical_to_materialized_sequences() {
    let path = fixture_path("testsrc2-256x144-30fps.mp4");
    let start = 0i64;
    let end = 24i64;
    let frames = decode_video_luma_span(&path, start, end).expect("decode span");
    assert_eq!(frames.len(), 25);

    let pt_cfg = PointTrackConfig::default();
    let pl_cfg = PlanarTrackConfig::default();
    let pos = [128.0, 72.0];
    let quad = [[64.0, 36.0], [192.0, 36.0], [192.0, 108.0], [64.0, 108.0]];
    let verts = vec![
        PathVertex {
            position: [0.30, 0.30],
            in_handle: [0.0, 0.0],
            out_handle: [0.0, 0.0],
        },
        PathVertex {
            position: [0.70, 0.30],
            in_handle: [0.0, 0.0],
            out_handle: [0.0, 0.0],
        },
        PathVertex {
            position: [0.70, 0.70],
            in_handle: [0.0, 0.0],
            out_handle: [0.0, 0.0],
        },
        PathVertex {
            position: [0.30, 0.70],
            in_handle: [0.0, 0.0],
            out_handle: [0.0, 0.0],
        },
    ];

    for (dir, ref_frame) in [
        (TrackDirection::Forward, 0i64),
        (TrackDirection::Backward, 24i64),
        (TrackDirection::Bidirectional, 12i64),
    ] {
        let ref_idx = (ref_frame - start) as usize;

        // 1. Point tracker
        let pt_stream = track_point_video(&path, start, end, ref_frame, pos, dir, &pt_cfg)
            .expect("point stream");
        let pt_mem = track_point_sequence(&frames, start, ref_idx, pos, dir, &pt_cfg)
            .expect("point sequence");
        assert_eq!(pt_stream.reference_frame, pt_mem.reference_frame);
        assert_eq!(pt_stream.samples.len(), pt_mem.samples.len());
        for (a, b) in pt_stream.samples.iter().zip(&pt_mem.samples) {
            assert_eq!(a.frame, b.frame);
            assert_eq!(a.position[0].to_bits(), b.position[0].to_bits());
            assert_eq!(a.position[1].to_bits(), b.position[1].to_bits());
            assert_eq!(a.confidence.to_bits(), b.confidence.to_bits());
            assert_eq!(a.occluded, b.occluded);
        }

        // 2. Planar tracker
        let pl_stream = track_planar_video(&path, start, end, ref_frame, quad, dir, &pl_cfg)
            .expect("planar stream");
        let pl_mem = track_planar_sequence(&frames, start, ref_idx, quad, dir, &pl_cfg)
            .expect("planar sequence");
        assert_eq!(pl_stream.samples.len(), pl_mem.samples.len());
        for (a, b) in pl_stream.samples.iter().zip(&pl_mem.samples) {
            assert_eq!(a.frame, b.frame);
            assert_eq!(a.occluded, b.occluded);
            assert_eq!(a.confidence.to_bits(), b.confidence.to_bits());
            for c in 0..9 {
                assert_eq!(a.homography[c].to_bits(), b.homography[c].to_bits());
            }
        }

        // 3. Mask tracker
        let mk_stream = track_mask_video(&path, start, end, ref_frame, &verts, dir, &pl_cfg)
            .expect("mask stream");
        let mk_mem = track_mask_sequence(&frames, start, ref_idx, &verts, dir, &pl_cfg)
            .expect("mask sequence");
        assert_eq!(mk_stream.samples.len(), mk_mem.samples.len());
        for (a, b) in mk_stream.samples.iter().zip(&mk_mem.samples) {
            assert_eq!(a.frame, b.frame);
            assert_eq!(a.vertices.len(), b.vertices.len());
            for (va, vb) in a.vertices.iter().zip(&b.vertices) {
                assert_eq!(va.position[0].to_bits(), vb.position[0].to_bits());
                assert_eq!(va.position[1].to_bits(), vb.position[1].to_bits());
            }
        }
    }
}

fn readback_canvas_rgba(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
    let (w, h) = (tex.width(), tex.height());
    let bpp: u32 = if tex.format() == wgpu::TextureFormat::Rgba32Float {
        16
    } else {
        8
    };
    let row = (w * bpp).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("p4.3b verify readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut px = [0.0f32; 4];
            for (c, slot) in px.iter_mut().enumerate() {
                if bpp == 16 {
                    let off = (y * row + x * 16 + c as u32 * 4) as usize;
                    *slot = f32::from_le_bytes(mapped[off..off + 4].try_into().unwrap());
                } else {
                    let off = (y * row + x * 8 + c as u32 * 2) as usize;
                    *slot = exr::prelude::f16::from_bits(u16::from_le_bytes([
                        mapped[off],
                        mapped[off + 1],
                    ]))
                    .to_f32();
                }
            }
            out.push(px);
        }
    }
    out
}

#[test]
fn p4_3b_wasm_staging_reuses_buffers_skips_redundant_blit_and_matches_values() {
    let gpu = Gpu::new(true).expect("GPU");
    let size = (640u32, 480u32); // 307,200 px -> exercises parallel row-chunk conversion (> 262,144)
    let rgba: Vec<u8> = (0..(size.0 * size.1))
        .flat_map(|_| [51u8, 102, 153, 255])
        .collect();

    for (format, working, tol) in [
        (
            wgpu::TextureFormat::Rgba16Float,
            WorkingFormat::Float16,
            0.004,
        ),
        (
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
            0.001,
        ),
    ] {
        let pool = TexturePool::default();
        let compositor = Compositor::with_pool(&gpu.device, format, working, pool.clone());
        let effects = Effects::new(&gpu.device, format, working).expect("effects");
        let passes = PersistentScenePasses::new(format, working, pool.clone());

        let src_u8 = Picture::upload(&gpu.device, &gpu.queue, &rgba, size);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p4.3b copy-src input"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let placement = editor_gpu::compositing::LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, size.0 as f32, size.1 as f32],
                viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            compositor.encode_placed(&gpu.device, &mut enc, &src_tex, (&placement, &src_u8, None));
            gpu.queue.submit([enc.finish()]);
        }
        let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));
        let pictures: HashMap<String, Picture> = [("m1".into(), src_pic)].into_iter().collect();

        let doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "p43b",
            "name": "P4.3b parity",
            "metadata": { "width": size.0, "height": size.1, "fps": 30, "backgroundColor": "#000000" },
            "timeline": {
                "tracks": [{
                    "id": "t1", "name": "V1", "kind": "video", "order": 0,
                    "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
                }],
                "items": [{
                    "id": "img1", "type": "image", "mediaId": "m1", "trackId": "t1",
                    "from": 0, "durationInFrames": 10,
                    "transform": { "x": 0, "y": 0, "width": size.0, "height": size.1, "rotation": 0, "opacity": 1 },
                    "effects": [{
                        "id": "w1",
                        "enabled": true,
                        "effect": {
                            "type": "gpu-effect",
                            "gpuEffectType": format!("wasm.{BUILTIN_WASM_TINT_GAIN_ID}"),
                            "params": { "gain": 1.5 }
                        }
                    }]
                }],
                "transitions": [], "keyframes": [], "compositions": []
            }
        });
        let project = Project::parse(&doc.to_string()).expect("project");
        let effect_kit = effects.kit();
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &|id| pictures.get(id).map(|p| (p, size)),
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: Some(&effect_kit),
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };

        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("p4.3b output canvas"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        // Run 4 frames to confirm staging buffer reuse (1 miss + 3 hits).
        for f in 0..4i64 {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = drawer
                .layers_with_passes(
                    &mut enc,
                    f,
                    size,
                    false,
                    Scene3dViewOptions::default(),
                    Some(&passes),
                )
                .expect("render wasm frame");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_over_background(&mut enc, &target, [0, 0, 0], &resolved)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        }

        let stats = compositor.staging_pool().stats();
        assert_eq!(stats.readback_misses, 1, "{working:?} readback misses");
        assert_eq!(stats.readback_hits, 3, "{working:?} readback hits");
        assert_eq!(stats.upload_misses, 1, "{working:?} upload misses");
        assert_eq!(stats.upload_hits, 3, "{working:?} upload hits");
        // Only 1 pooled output texture was needed (skipped redundant encode_placed readback blit!).
        assert_eq!(
            pool.made(),
            1,
            "{working:?} expected 1 pooled output texture (no redundant blit)"
        );

        let out = readback_canvas_rgba(&gpu, &target);
        // Expected: [51/255, 102/255, 153/255] * 1.5 = [0.3, 0.6, 0.9], alpha = 1.0
        for &idx in &[0usize, out.len() / 2, out.len() - 1] {
            let px = out[idx];
            assert!(
                (px[0] - 0.3).abs() <= tol
                    && (px[1] - 0.6).abs() <= tol
                    && (px[2] - 0.9).abs() <= tol
                    && (px[3] - 1.0).abs() <= tol,
                "{working:?} pixel {idx} mismatch: got {px:?}"
            );
        }
    }
}
