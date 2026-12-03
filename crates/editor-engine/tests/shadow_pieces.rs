//! Shadow-removal cleaned piece frame swapping (`shadowRemoval.pieces`, Wave 11C).

use editor_core::project::Project;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn render_frame_bytes_with_media(
    gpu: &Gpu,
    project: &Project,
    media: HashMap<String, PathBuf>,
    frame: i64,
) -> Vec<u8> {
    let importer = Importer::new(gpu).expect("importer");
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let from_path =
        |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, s: f64| {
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
        retime: None,
        source_cache: None,
    };
    let drawer = FrameDrawer {
        device: &gpu.device,
        compositor: &compositor,
        format,
        project,
        pictures: &|_| None,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: Some(&kit),
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shadow canvas"),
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
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placed = drawer.layers(&mut encoder, frame).expect("layers");
    let resolved = drawer.resolve(&placed).expect("resolve");
    compositor.encode_layers(&gpu.device, &mut encoder, &canvas, [0, 0, 0], &resolved);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shadow readback"),
        size: 1024 * 144,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024),
                rows_per_image: Some(144),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    let slice = readback.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let bytes = slice.get_mapped_range().unwrap().to_vec();
    drop(videos);
    bytes
}

fn render_frame_bytes(gpu: &Gpu, project: &Project, clip: &Path, frame: i64) -> Vec<u8> {
    render_frame_bytes_with_media(
        gpu,
        project,
        HashMap::from([("m".into(), clip.to_path_buf())]),
        frame,
    )
}

#[test]
fn shadow_piece_swaps_frames_in_range_and_falls_back_outside() {
    let gpu = Gpu::new(false).expect("the GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let piece_path = "tests/fixtures/testsrc2-256x144-30fps.mp4";

    let baseline_json = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let swapped_json = format!(
        r##"{{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"}},
      "timeline": {{"tracks": [{{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}}],
        "items": [{{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {{"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}},
          "shadowRemoval": {{"mark": {{"x": 64, "y": 64, "sourceFrame": 10, "radius": 12}}, "ranges": [], "pending": [],
            "pieces": [{{"jobId": "job-1", "path": "{piece_path}", "startFrame": 10, "frames": 5}}]}}}}],
        "transitions": [], "keyframes": [], "compositions": []}}}}"##
    );

    let base_proj = Project::parse(baseline_json).expect("baseline");
    let swap_proj = Project::parse(&swapped_json).expect("swapped");

    let base_f2 = render_frame_bytes(&gpu, &base_proj, &clip, 2);
    let base_f5 = render_frame_bytes(&gpu, &base_proj, &clip, 5);
    let base_f12 = render_frame_bytes(&gpu, &base_proj, &clip, 12);

    // Outside [10, 15): frame 5 plays original frame 5.
    let swap_f5 = render_frame_bytes(&gpu, &swap_proj, &clip, 5);
    assert_eq!(swap_f5, base_f5, "outside piece range should play original");

    // Inside [10, 15): frame 12 decodes relative frame (12 - 10) = 2 of piece!
    let swap_f12 = render_frame_bytes(&gpu, &swap_proj, &clip, 12);
    assert_eq!(
        swap_f12, base_f2,
        "inside piece range should play piece relative frame 2"
    );
    assert_ne!(
        swap_f12, base_f12,
        "piece frame 2 differs from original frame 12"
    );
}

#[test]
fn shadow_piece_resolves_workspace_relative_path_and_newest_overlapping_range_priority() {
    let gpu = Gpu::new(false).expect("the GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");

    let baseline_json = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let overlap_json = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1},
          "shadowRemoval": {
            "mark": {"x": 64, "y": 64, "sourceFrame": 10, "radius": 12},
            "ranges": [
              {"jobId": "job-1", "startFrame": 10, "endFrame": 25},
              {"jobId": "job-2", "startFrame": 25, "endFrame": 35}
            ],
            "pending": [],
            "pieces": [
              {"jobId": "job-1", "path": "media/m/shadow/job1.mp4", "startFrame": 10, "frames": 20},
              {"jobId": "job-2", "path": "media/m/shadow/job2.mp4", "startFrame": 20, "frames": 20}
            ]
          }}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let fallback_newest_json = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1},
          "shadowRemoval": {
            "mark": {"x": 64, "y": 64, "sourceFrame": 10, "radius": 12},
            "ranges": [],
            "pending": [],
            "pieces": [
              {"jobId": "job-1", "path": "media/m/shadow/job1.mp4", "startFrame": 10, "frames": 20},
              {"jobId": "job-2", "path": "media/m/shadow/job2.mp4", "startFrame": 20, "frames": 20}
            ]
          }}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;

    let base_proj = Project::parse(baseline_json).expect("baseline");
    let overlap_proj = Project::parse(overlap_json).expect("overlap");
    let fallback_proj = Project::parse(fallback_newest_json).expect("fallback");

    // Workspace-relative `piece.path` resolved ONLY through `media` map (not on disk relative to `clip`).
    let media_map = || {
        HashMap::from([
            ("m".into(), clip.clone()),
            ("media/m/shadow/job1.mp4".into(), clip.clone()),
            ("media/m/shadow/job2.mp4".into(), clip.clone()),
        ])
    };

    let base_f2 = render_frame_bytes(&gpu, &base_proj, &clip, 2);
    let base_f6 = render_frame_bytes(&gpu, &base_proj, &clip, 6);
    let base_f12 = render_frame_bytes(&gpu, &base_proj, &clip, 12);

    // At frame 22: both job-1 [10,30) and job-2 [20,40) cover 22, only job-1's range [10,25) owns it -> job-1 relative frame 12.
    let f22 = render_frame_bytes_with_media(&gpu, &overlap_proj, media_map(), 22);
    assert_eq!(
        f22, base_f12,
        "older job-1 must win when its own range covers 22 and newer job-2 did not"
    );

    // At frame 26: job-2's range [25,35) covers 26 -> newest job-2 wins -> relative frame 6.
    let f26 = render_frame_bytes_with_media(&gpu, &overlap_proj, media_map(), 26);
    assert_eq!(
        f26, base_f6,
        "newer job-2 must win when its own range covers 26"
    );

    // With empty ranges at overlap frame 22: newest covering piece (job-2) wins -> relative frame 2.
    let f22_newest = render_frame_bytes_with_media(&gpu, &fallback_proj, media_map(), 22);
    assert_eq!(
        f22_newest, base_f2,
        "newest covering piece must win when no range matches"
    );
}

#[test]
fn shadow_piece_rejects_traversal_and_unmapped_absolute_paths() {
    let gpu = Gpu::new(false).expect("the GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let abs_piece = clip.to_string_lossy().replace('\\', "\\\\");

    let baseline_json = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let traversal_json = format!(
        r##"{{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {{"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"}},
      "timeline": {{"tracks": [{{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}}],
        "items": [{{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {{"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}},
          "shadowRemoval": {{"mark": {{"x": 64, "y": 64, "sourceFrame": 10, "radius": 12}}, "ranges": [], "pending": [],
            "pieces": [
              {{"jobId": "job-abs", "path": "{abs_piece}", "startFrame": 10, "frames": 5}},
              {{"jobId": "job-rel", "path": "../fixtures/testsrc2-256x144-30fps.mp4", "startFrame": 10, "frames": 5}},
              {{"jobId": "job-fn", "fileName": "../fixtures/testsrc2-256x144-30fps.mp4", "startFrame": 10, "frames": 5}}
            ]}}}}],
        "transitions": [], "keyframes": [], "compositions": []}}}}"##
    );

    let base_proj = Project::parse(baseline_json).expect("baseline");
    let trav_proj = Project::parse(&traversal_json).expect("traversal");
    let base_f12 = render_frame_bytes(&gpu, &base_proj, &clip, 12);
    let trav_f12 = render_frame_bytes(&gpu, &trav_proj, &clip, 12);
    assert_eq!(
        trav_f12, base_f12,
        "absolute and .. traversal piece paths must be ignored and fall back to original clip"
    );
}
