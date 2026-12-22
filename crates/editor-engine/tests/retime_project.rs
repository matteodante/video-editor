#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::kits::Effects;
use editor_engine::retime::RetimePasses;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::color::ColorSpaceRegistry;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn project_json(
    source_duration: i64,
    shutter_degrees: f64,
    smooth_slow_motion: &str,
    extra_video_fields: &str,
    use_curve: bool,
) -> String {
    let timing_fields = if use_curve {
        r#""speedCurve": {
        "keys": [
          { "frame": 0, "speed": 4.0, "ease": "smooth" },
          { "frame": 9, "speed": 0.45 },
          { "frame": 21, "speed": 0.45, "ease": "smooth" },
          { "frame": 30, "speed": 4.0 }
        ]
      },"#
    } else {
        r#""speed": 1,"#
    };
    format!(
        r##"{{
  "schemaVersion": "2.1",
  "id": "retime-test",
  "name": "retime-test",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0",
      "trackId": "t0",
      "from": 0,
      "durationInFrames": 30,
      "type": "video",
      "mediaId": "m",
      "sourceWidth": 256,
      "sourceHeight": 144,
      "sourceFps": 30,
      "sourceStart": 0,
      "sourceDuration": {source_duration},
      "embeddedAudioMuted": true,
      {timing_fields}
      "motionBlur": {{
        "shutterDegrees": {shutter_degrees},
        "smoothSlowMotion": "{smooth_slow_motion}",
        "flowDetail": "normal",
        "flowEdges": "mix"
      }}{extra_video_fields},
      "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }}
}}"##
    )
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        let mut e = 127 - 14;
        let mut f = frac;
        while (f & 0x0400) == 0 {
            f <<= 1;
            e -= 1;
        }
        f &= 0x03FF;
        f32::from_bits(sign | (e << 23) | (f << 13))
    } else if exp == 31 {
        f32::from_bits(sign | 0x7F80_0000 | (frac << 13))
    } else {
        f32::from_bits(sign | ((exp + 127 - 15) << 23) | (frac << 13))
    }
}

fn readback_rgba16f(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    mut encoder: wgpu::CommandEncoder,
) -> Vec<f32> {
    let (w, h) = (texture.width(), texture.height());
    let row = (w * 8).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("retime readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let raw = slice.get_mapped_range().expect("mapped");
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..(w * 4) {
            let at = (y * row + x * 2) as usize;
            let bits = u16::from_le_bytes([raw[at], raw[at + 1]]);
            out.push(f16_to_f32(bits));
        }
    }
    out
}

fn render_project_pixels(
    gpu: &Gpu,
    project: &Project,
    clip: &Path,
    frames_to_render: &[i64],
    with_effects: bool,
) -> Vec<Vec<f32>> {
    let importer = Importer::new(gpu).expect("importer");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip.to_path_buf())]),
    );
    let format = wgpu::TextureFormat::Rgba16Float;
    let working = WorkingFormat::Float16;
    let compositor = Compositor::new(&gpu.device, format, working);
    let retime = RetimePasses::new(working);
    let registry = Arc::new(ColorSpaceRegistry::with_defaults());
    let effects_passes = Effects::with_pool_and_color_spaces(
        &gpu.device,
        format,
        working,
        compositor.pool().clone(),
        registry,
    )
    .expect("effects passes");
    let effect_kit = effects_passes.kit();
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, s: f64| {
        videos.frame_from_path(e, l, k, p, s)
    };
    let orig = |m: &str| videos.original_path(m);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&from_path),
        original_path: Some(&orig),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: false,
    };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
        pictures: &|_| None,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: with_effects.then_some(&effect_kit),
        pin: None,
        video: Some(&kit),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("retime canvas"),
        size: wgpu::Extent3d {
            width: 256,
            height: 144,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let mut out = Vec::with_capacity(frames_to_render.len());
    for &frame in frames_to_render {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer.layers(&mut encoder, frame).expect("drawer.layers");
        assert_eq!(placed.len(), 1);
        let resolved = drawer.resolve(&placed).expect("drawer.resolve");
        compositor.encode_layers(
            &gpu.device,
            &mut encoder,
            &canvas,
            project.background,
            &resolved,
        );
        let pixels = readback_rgba16f(gpu, &canvas, encoder);
        videos.retire(&gpu.queue);
        assert!(pixels.iter().all(|v| v.is_finite()), "non-finite pixel");
        let max_rgb = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c[0].max(c[1]).max(c[2]))
            .fold(0.0_f32, f32::max);
        assert!(
            max_rgb > 0.1,
            "expected non-black rendered frame at {frame}"
        );
        out.push(pixels);
    }
    drop(videos);
    out
}

fn mean_abs_rgb_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    let mut sum = 0.0_f64;
    let mut count = 0usize;
    for (ca, cb) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()) {
        for ch in 0..3 {
            sum += f64::from((ca[ch] - cb[ch]).abs());
            count += 1;
        }
    }
    (sum / count.max(1) as f64) as f32
}

#[test]
fn renders_speed_curve_optical_flow_and_vector_blur_frames() {
    let gpu = Gpu::new(true).expect("GPU with validation");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let piece_path = "tests/fixtures/testsrc2-256x144-30fps.mp4";

    let blur_proj =
        Project::parse(&project_json(60, 180.0, "optical-flow", "", true)).expect("blur proj");
    let sharp_proj =
        Project::parse(&project_json(60, 0.0, "optical-flow", "", true)).expect("sharp proj");
    let blend_proj = Project::parse(&project_json(60, 0.0, "blend", "", true)).expect("blend proj");

    let blur_frames = render_project_pixels(&gpu, &blur_proj, &clip, &[1, 15], false);
    let sharp_frames = render_project_pixels(&gpu, &sharp_proj, &clip, &[1, 15], false);
    let blend_frames = render_project_pixels(&gpu, &blend_proj, &clip, &[15], false);

    let blur_diff = mean_abs_rgb_diff(&blur_frames[0], &sharp_frames[0]);
    assert!(
        blur_diff > 0.002,
        "180deg vector blur should measurably differ from 0deg shutter at frame 1 (diff={blur_diff})"
    );

    let flow_vs_blend = mean_abs_rgb_diff(&sharp_frames[1], &blend_frames[0]);
    assert!(
        flow_vs_blend > 0.0005,
        "optical-flow slow-mo frame 15 should differ from frame blend (diff={flow_vs_blend})"
    );

    let clip_end_proj =
        Project::parse(&project_json(24, 180.0, "optical-flow", "", true)).expect("clip end proj");
    render_project_pixels(&gpu, &clip_end_proj, &clip, &[28, 29], false);

    let shadow_extra = format!(
        r#", "shadowRemoval": {{"mark": {{"x": 64, "y": 64, "sourceFrame": 10, "radius": 12}}, "ranges": [], "pending": [], "pieces": [{{"jobId": "job-1", "path": "{piece_path}", "startFrame": 10, "frames": 10}}]}}"#
    );
    let base_1x =
        Project::parse(&project_json(60, 0.0, "optical-flow", "", false)).expect("base 1x");
    let shadow_1x = Project::parse(&project_json(60, 0.0, "optical-flow", &shadow_extra, false))
        .expect("shadow + retime");
    let base_f12 = render_project_pixels(&gpu, &base_1x, &clip, &[12], true);
    let shadow_f12 = render_project_pixels(&gpu, &shadow_1x, &clip, &[12], true);
    let base_f2 = render_project_pixels(&gpu, &base_1x, &clip, &[2], true);
    assert!(
        mean_abs_rgb_diff(&shadow_f12[0], &base_f12[0]) > 0.005,
        "shadowRemoval piece should swap inside range even when motionBlur is active"
    );
    assert!(
        mean_abs_rgb_diff(&shadow_f12[0], &base_f2[0]) < 1e-4,
        "shadow piece relative frame 2 should match clip frame 2"
    );

    let hlg_proj = Project::parse(&project_json(
        60,
        180.0,
        "optical-flow",
        r#", "inputColor": "rec2020-hlg""#,
        true,
    ))
    .expect("hlg + motionBlur");
    let hlg_frames = render_project_pixels(&gpu, &hlg_proj, &clip, &[1], true);
    let hlg_diff = mean_abs_rgb_diff(&hlg_frames[0], &blur_frames[0]);
    assert!(
        hlg_diff > 0.005,
        "rec2020-hlg inputColor before VectorBlur should measurably differ from untreated blur frame (diff={hlg_diff})"
    );
}

#[test]
fn vector_blur_honors_high_detail_and_avoids_phase_half_snap() {
    let gpu = Gpu::new(true).expect("GPU with validation");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");

    // 1) Verify flowDetail: "high" is honored on the multi-sample VectorBlur path (retime.rs:648, 669).
    let normal_json = project_json(60, 180.0, "optical-flow", "", true);
    let high_json = normal_json.replace(r#""flowDetail": "normal""#, r#""flowDetail": "high""#);
    let normal_proj = Project::parse(&normal_json).expect("normal proj");
    let high_proj = Project::parse(&high_json).expect("high proj");
    let normal_f1 = render_project_pixels(&gpu, &normal_proj, &clip, &[1], false);
    let high_f1 = render_project_pixels(&gpu, &high_proj, &clip, &[1], false);
    let detail_diff = mean_abs_rgb_diff(&normal_f1[0], &high_f1[0]);
    assert!(
        detail_diff > 1e-5,
        "flowDetail: high should measurably differ from normal on VectorBlur path (diff={detail_diff})"
    );

    // 2) Verify slow-mo optical-flow motion blur is smooth across phase == 0.5 (no snap).
    let slow_json = r##"{
  "schemaVersion": "2.1",
  "id": "slow-phase-test",
  "name": "slow-phase-test",
  "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
    "items": [{
      "id": "v0",
      "trackId": "t0",
      "from": 0,
      "durationInFrames": 120,
      "type": "video",
      "mediaId": "m",
      "sourceWidth": 256,
      "sourceHeight": 144,
      "sourceFps": 30,
      "sourceStart": 5,
      "sourceDuration": 60,
      "embeddedAudioMuted": true,
      "speed": 0.02,
      "motionBlur": {
        "shutterDegrees": 360.0,
        "smoothSlowMotion": "optical-flow",
        "flowDetail": "normal",
        "flowEdges": "mix"
      },
      "transform": { "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }
    }],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;
    // At speed=0.02, timeline frame 24 -> phase=0.48, frame 25 -> phase=0.50, frame 26 -> phase=0.52.
    let slow_proj = Project::parse(slow_json).expect("slow proj");
    let frames = render_project_pixels(&gpu, &slow_proj, &clip, &[23, 24, 25, 26], false);
    let step_pre = mean_abs_rgb_diff(&frames[0], &frames[1]); // 0.46 -> 0.48
    let step_to_half = mean_abs_rgb_diff(&frames[1], &frames[2]); // 0.48 -> 0.50
    let step_across_half = mean_abs_rgb_diff(&frames[2], &frames[3]); // 0.50 -> 0.52
    let baseline = step_pre.max(step_to_half).max(1e-4);
    assert!(
        step_across_half <= baseline * 2.2,
        "discontinuous jump across phase=0.5: pre={step_pre:.6}, to_half={step_to_half:.6}, across_half={step_across_half:.6}"
    );
}

#[test]
fn reversed_video_renders_frames_back_to_front() {
    let gpu = Gpu::new(true).expect("GPU with validation");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");

    let make_json = |reversed: bool| {
        let rev_field = if reversed {
            r#""isReversed": true,"#
        } else {
            ""
        };
        format!(
            r##"{{
  "schemaVersion": "2.1",
  "id": "rev-test",
  "name": "rev-test",
  "metadata": {{ "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" }},
  "timeline": {{
    "tracks": [{{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }}],
    "items": [{{
      "id": "v0",
      "trackId": "t0",
      "from": 0,
      "durationInFrames": 30,
      "type": "video",
      "mediaId": "m",
      "sourceWidth": 256,
      "sourceHeight": 144,
      "sourceFps": 30,
      "sourceStart": 0,
      "sourceEnd": 30,
      "sourceDuration": 60,
      "embeddedAudioMuted": true,
      {rev_field}
      "speed": 1,
      "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
    }}],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }}
}}"##
        )
    };

    let fwd_proj = Project::parse(&make_json(false)).expect("forward project");
    let rev_proj = Project::parse(&make_json(true)).expect("reversed project");

    let fwd = render_project_pixels(&gpu, &fwd_proj, &clip, &[0, 14, 29], false);
    let rev = render_project_pixels(&gpu, &rev_proj, &clip, &[0, 15, 29], false);

    // Reversed frame 0 maps to source frame 29 (matching forward frame 29).
    let rev0_vs_fwd29 = mean_abs_rgb_diff(&rev[0], &fwd[2]);
    let rev0_vs_fwd0 = mean_abs_rgb_diff(&rev[0], &fwd[0]);
    assert!(
        rev0_vs_fwd29 < 1e-4,
        "reversed frame 0 should match forward frame 29 (diff={rev0_vs_fwd29})"
    );
    assert!(
        rev0_vs_fwd0 > 1e-2,
        "test fixture frames 0 and 29 should differ (diff={rev0_vs_fwd0})"
    );

    // Reversed frame 15 maps to source frame 14 (matching forward frame 14).
    let rev15_vs_fwd14 = mean_abs_rgb_diff(&rev[1], &fwd[1]);
    assert!(
        rev15_vs_fwd14 < 1e-4,
        "reversed frame 15 should match forward frame 14 (diff={rev15_vs_fwd14})"
    );

    // Reversed frame 29 maps to source frame 0 (matching forward frame 0).
    let rev29_vs_fwd0 = mean_abs_rgb_diff(&rev[2], &fwd[0]);
    assert!(
        rev29_vs_fwd0 < 1e-4,
        "reversed frame 29 should match forward frame 0 (diff={rev29_vs_fwd0})"
    );
}
