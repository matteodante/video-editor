#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn render_frame_bytes_with_media(
    gpu: &Gpu,
    project: &Project,
    media: HashMap<String, PathBuf>,
    frame: i64,
) -> Vec<u8> {
    render_checked(gpu, project, media, frame, false).unwrap()
}

fn render_checked(
    gpu: &Gpu,
    project: &Project,
    media: HashMap<String, PathBuf>,
    frame: i64,
    strict: bool,
) -> Result<Vec<u8>, String> {
    let importer = Importer::new(gpu).expect("importer");
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let from_path =
        |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
    let orig = |m: &str| videos.original_path(m);
    let retime = editor_engine::retime::RetimePasses::new(WorkingFormat::Float16);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&from_path),
        original_path: Some(&orig),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: strict,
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
        effects: None,
        pin: None,
        video: Some(&kit),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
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
    let placed = drawer.layers(&mut encoder, frame)?;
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
    Ok(bytes)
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

    let baseline_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let swapped_json = format!(
        r##"{{"schemaVersion": "2.1", "id": "p", "name": "p",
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

    let swap_f5 = render_frame_bytes(&gpu, &swap_proj, &clip, 5);
    assert_eq!(swap_f5, base_f5, "outside piece range should play original");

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

    let baseline_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let overlap_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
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
    let fallback_newest_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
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

    let f22 = render_frame_bytes_with_media(&gpu, &overlap_proj, media_map(), 22);
    assert_eq!(
        f22, base_f12,
        "older job-1 must win when its own range covers 22 and newer job-2 did not"
    );

    let f26 = render_frame_bytes_with_media(&gpu, &overlap_proj, media_map(), 26);
    assert_eq!(
        f26, base_f6,
        "newer job-2 must win when its own range covers 26"
    );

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

    let baseline_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let traversal_json = format!(
        r##"{{"schemaVersion": "2.1", "id": "p", "name": "p",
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

#[test]
fn engine_api_render_frame_rgba_resolves_mapped_shadow_pieces() {
    let gpu = Gpu::new(false).expect("the GPU");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");

    let baseline_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;
    let swapped_json = r##"{"schemaVersion": "2.1", "id": "p", "name": "p",
      "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
          "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
          "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1},
          "shadowRemoval": {"mark": {"x": 64, "y": 64, "sourceFrame": 10, "radius": 12}, "ranges": [], "pending": [],
            "pieces": [{"jobId": "job-api-1", "path": "media/m/shadow/api-piece.mp4", "startFrame": 10, "frames": 10}]}}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;

    let media = HashMap::from([
        ("m".into(), clip.clone()),
        ("media/m/shadow/api-piece.mp4".into(), clip.clone()),
        ("job-api-1".into(), clip),
    ]);
    let without_piece = HashMap::from([("m".to_owned(), media["m"].clone())]);
    let base_api = editor_engine::api::EngineApi::open(baseline_json, media.clone()).expect("base");
    let swap_api = editor_engine::api::EngineApi::open(swapped_json, media).expect("swap");

    let (_, _, base_f2) = base_api.render_frame_rgba(&gpu, 2, false).expect("base f2");
    let (_, _, base_f12) = base_api
        .render_frame_rgba(&gpu, 12, false)
        .expect("base f12");
    let (_, _, swap_f12) = swap_api
        .render_frame_rgba(&gpu, 12, false)
        .expect("swap f12");
    assert_eq!(
        swap_f12, base_f2,
        "EngineApi::render_frame_rgba must resolve shadow piece via media_files map"
    );
    assert_ne!(swap_f12, base_f12);

    let preview =
        editor_engine::api::EngineApi::open(swapped_json, without_piece).expect("preview");
    let (_, _, preview_f12) = preview
        .render_frame_rgba(&gpu, 12, false)
        .expect("preview f12");
    assert_eq!(
        preview_f12, base_f12,
        "the preview shows the original while a piece is missing"
    );
}

#[test]
fn strict_render_does_not_hit_preview_cache_for_missing_shadow_piece() {
    use editor_engine::disk_cache::DiskCacheConfig;
    use editor_engine::kits::Effects;
    use editor_engine::render_graph::TwoTierNodeCache;

    let gpu = Gpu::new(true).expect("gpu");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let dir = std::env::temp_dir().join(format!("editor-shadow-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("mkdir");

    let effected_missing = Project::parse(
        r##"{"schemaVersion":"2.1","id":"p","name":"p",
          "metadata":{"width":256,"height":144,"fps":30,"backgroundColor":"#000000"},
          "timeline":{"tracks":[{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}],
            "items":[{"id":"v","trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
              "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1,
              "effects":[{"id":"fx","enabled":true,"effect":{"type":"gpu-effect","gpuEffectType":"gpu-contrast","params":{"amount":1.1}}}],
              "shadowRemoval":{"ranges":[],"pieces":[{"jobId":"j1","path":"shadow/gone.mp4","startFrame":10,"frames":10}]}}],
            "transitions":[],"keyframes":[],"compositions":[]}}"##,
    )
    .expect("parse");
    let media = HashMap::from([("m".into(), clip)]);

    let run = |cache: &TwoTierNodeCache, require_providers: bool| -> Result<(), String> {
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media.clone());
        let format = wgpu::TextureFormat::Rgba32Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let pool = compositor.pool().clone();
        let effects = Effects::with_pool(&gpu.device, format, WorkingFormat::Float16, pool)?;
        let effect_kit = effects.kit();
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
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
            retime: None,
            require_providers,
        };
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &effected_missing,
            pictures: &|_| None,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: Some(&effect_kit),
            pin: None,
            video: Some(&kit),
            media_paths: Some(&media),
            node_cache: Some(cache),
            svg_cache: None,
            color: None,
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let res = drawer.layers(&mut encoder, 12);
        if res.is_ok() {
            gpu.queue.submit([encoder.finish()]);
            videos.retire(&gpu.queue);
            cache.flush_pending_disk_writes(&gpu.device)?;
        } else {
            drop(encoder);
            videos.abandon();
        }
        res.map(|_| ())
    };

    let preview_cache = TwoTierNodeCache::open(
        32 * 1024 * 1024,
        Some(DiskCacheConfig::with_dir(&cache_dir, 64 * 1024 * 1024)),
    )
    .expect("cache");
    run(&preview_cache, false).expect("preview caches fallback");
    let strict_cache = TwoTierNodeCache::open(
        32 * 1024 * 1024,
        Some(DiskCacheConfig::with_dir(&cache_dir, 64 * 1024 * 1024)),
    )
    .expect("cache2");
    let err = run(&strict_cache, true)
        .expect_err("strict render must refuse instead of hitting preview cache");
    assert!(err.contains("shadow/gone.mp4"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn strict_render_refuses_stabilized_clip_when_stabilization_inputs_are_missing() {
    use editor_engine::retime::RetimePasses;
    use editor_engine::scene::{ClipStageProvider, StageOutput, VideoStageRequest};
    use editor_gpu::pool::TexturePool;

    struct NoopStage;
    impl ClipStageProvider for NoopStage {
        fn apply_video_stage(
            &self,
            _device: &wgpu::Device,
            _queue: &wgpu::Queue,
            _encoder: &mut wgpu::CommandEncoder,
            _pool: &TexturePool,
            _format: wgpu::TextureFormat,
            _source_texture: &wgpu::Texture,
            _req: &VideoStageRequest<'_>,
        ) -> Result<StageOutput, String> {
            Ok(None)
        }
    }

    let gpu = Gpu::new(true).expect("gpu");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let media = HashMap::from([("m".into(), clip)]);
    let stage = NoopStage;

    for (case, mb) in [
        ("direct", ""),
        ("retime", r#","motionBlur":{"shutterDegrees":180}"#),
    ] {
        let project = Project::parse(&format!(
            r##"{{"schemaVersion":"2.1","id":"p","name":"p",
              "metadata":{{"width":256,"height":144,"fps":30,"backgroundColor":"#000000"}},
              "timeline":{{"tracks":[{{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}}],
                "items":[{{"id":"shaky","trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
                  "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1,
                  "stabilization":{{"enabled":true,"method":"Default"}}{mb}}}],
                "transitions":[],"keyframes":[],"compositions":[]}}}}"##
        ))
        .expect("parse stab");
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media.clone());
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let retime = RetimePasses::new(WorkingFormat::Float16);
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: None,
            original_path: None,
            resolved_path: None,
            stages: Some(&stage),
            queue: Some(&gpu.queue),
            retime: Some(&retime),
            require_providers: true,
        };
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &|_| None,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: Some(&kit),
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let err = drawer.layers(&mut encoder, 12).map(|_| ()).expect_err(case);
        drop(encoder);
        videos.abandon();
        assert!(
            err.contains("shaky") && err.contains("stabilization"),
            "{case}: {err}"
        );
    }
}

#[test]
fn moving_patch_composites_only_covered_pixels_and_requires_its_file_for_export() {
    // Read the same fixture as a stacked video, with luma in the lower half as the matte.
    // Decode its second picture independently to check the frame offset and blend weights.
    let gpu = Gpu::new(true).unwrap();
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let media = HashMap::from([
        ("m".into(), clip.clone()),
        ("patch.mp4".into(), clip.clone()),
    ]);
    let raw = r##"{"schemaVersion":"2.1","id":"p","name":"p",
      "metadata":{"width":256,"height":144,"fps":30,"backgroundColor":"#000000"},
      "timeline":{"tracks":[{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}],
        "items":[{"id":"v","trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
          "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1,
          "shadowRemoval":{"pieces":[{"jobId":"p1","path":"patch.mp4","startFrame":10,"frames":2,
            "patch":{"width":256,"height":72,"origins":[[0,0],[0,42]]}}]}}],
        "transitions":[],"keyframes":[],"compositions":[]}}"##;
    let project = Project::parse(raw).unwrap();
    let original = render_frame_bytes(&gpu, &project, &clip, 11);
    let stacked = render_frame_bytes(&gpu, &project, &clip, 1);
    let mut decoder = editor_media::decode::SoftwareDecoder::open(&clip).unwrap();
    decoder.next_frame().unwrap();
    let matte = decoder.next_frame().unwrap().unwrap();
    assert_eq!(matte.info.format, editor_types::PixelFormat::Nv12);
    let actual = render_checked(&gpu, &project, media.clone(), 11, true).unwrap();
    let mut replaced = 0;
    for (i, pixel) in actual.as_chunks::<4>().0.iter().enumerate() {
        let before = &original[4 * i..4 * i + 4];
        if !(42..114).contains(&(i / 256)) {
            assert_eq!(pixel, before);
            continue;
        }
        let offset = i - 42 * 256;
        let y = f32::from(matte.planes[0][offset + 72 * 256]);
        let alpha = ((y - 16.) / 219. - 0.008) / 0.984;
        if alpha <= 0. {
            assert_eq!(pixel, before);
        } else {
            // `stacked` was decoded without `stacked_alpha`, so its seam row (y = 71)
            // blends 4:2:0 chroma across into the lower half, whereas `actual` clamps it.
            if offset / 256 < 71 {
                for c in 0..3 {
                    let src = f32::from(before[c]);
                    let fill = f32::from(stacked[4 * offset + c]);
                    let expected = src + (fill - src) * alpha.min(1.);
                    assert!(
                        (f32::from(pixel[c]) - expected).abs() <= 2.,
                        "pixel {i}, channel {c}"
                    );
                }
            }
            replaced += usize::from(pixel != before);
        }
    }
    assert!(
        replaced > 100,
        "expected visible contributions from the upper half"
    );
    let slow = Project::parse(&raw.replace(
        r#""speed":1"#,
        r#""speed":0.5,"motionBlur":{"shutterDegrees":0,"smoothSlowMotion":"optical-flow"}"#,
    ))
    .unwrap();
    assert_eq!(
        render_checked(&gpu, &slow, media.clone(), 22, true).unwrap(),
        actual
    );
    // The fractional frame requires both patched inputs to optical flow.
    render_checked(&gpu, &slow, media, 21, true).unwrap();
    for (timeline, frame) in [(&project, 11), (&slow, 21)] {
        let originals = HashMap::from([("m".into(), clip.clone())]);
        let err = render_checked(&gpu, timeline, originals, frame, true).unwrap_err();
        assert!(err.contains("patch.mp4"), "{err}");
    }
}
