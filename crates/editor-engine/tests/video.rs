//! A video layer's frame lease through the scene (`editor_engine::video`): it lives while the layer shows the frame (or
//! keeps it as the frame before the one shown) and until the work that reads it has run on the GPU, and not past it. One test in its own binary: the count of live leases
//! is the process's.

use editor_core::project::Project;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::{Importer, live_leases};
use std::collections::HashMap;
use std::path::PathBuf;

const PROJECT: &str = r##"{"schemaVersion": 15, "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

#[test]
fn a_video_frame_s_lease_lives_until_its_work_has_run() {
    let gpu = Gpu::new(false).expect("the GPU");
    let importer = Importer::new(&gpu).expect("the importer");
    let project = Project::parse(PROJECT).expect("the project");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    );
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: None,
        resolved_path: None,
        stages: None,
        queue: None,
        retime: None,
        source_cache: None,
    };
    let drawer = FrameDrawer {
        device: &gpu.device,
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
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("canvas"),
        size: wgpu::Extent3d {
            width: 256,
            height: 144,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let before = live_leases();
    let poll = || {
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll")
    };
    let draw = |frame: i64| {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer.layers(&mut encoder, frame).expect("the frame");
        assert_eq!(placed.len(), 1);
        let layers = drawer.resolve(&placed).expect("resolved");
        compositor.encode_layers(&gpu.device, &mut encoder, &canvas, [0, 0, 0], &layers);
        drop(layers);
        encoder
    };

    // a frame shown: its hardware lease stays live only until YUV->linear GPU work is retired
    let encoder = draw(10);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    poll();
    assert_eq!(live_leases() - before, 0, "released after GPU conversion");

    // the next frame: also retires immediately while the linear frame stays cached
    let encoder = draw(11);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    poll();
    assert_eq!(live_leases() - before, 0, "released after frame 11 submit");

    // the same frame again, and back to the frame before: served from cache with no new lease and no seek
    let seeks = videos.seeks();
    for n in [11, 10, 11] {
        let encoder = draw(n);
        assert_eq!(
            (videos.pending(), live_leases() - before),
            (0, 0),
            "frame {n}"
        );
        gpu.queue.submit([encoder.finish()]);
        videos.retire(&gpu.queue);
    }
    assert_eq!(videos.seeks(), seeks, "back one frame without a seek");

    // dropped unsubmitted: pending lease retired and reader forgets position
    let encoder = draw(20);
    assert_eq!((videos.pending(), live_leases() - before), (1, 1));
    drop(encoder);
    videos.abandon();
    poll();
    assert_eq!(live_leases(), before);
    // read again after the abandon: the reader seeks back to it
    let seeks = videos.seeks();
    let encoder = draw(20);
    assert_eq!(videos.seeks(), seeks + 1);
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);
    drop(videos);
    poll();
    assert_eq!(
        live_leases(),
        before,
        "every lease given back when the frames are let go"
    );
}
