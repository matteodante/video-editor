//! Integration test for project-level `speedCurve` + `motionBlur` (`OpticalFlow` slow-mo &
//! `VectorBlur` shutter blur) rendered through [`FrameDrawer`].

use editor_core::project::Project;
use editor_engine::retime::RetimePasses;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use std::collections::HashMap;
use std::path::PathBuf;

const PROJECT: &str = r##"{
  "schemaVersion": 15,
  "id": "retime-test",
  "name": "retime-test",
  "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
    "items": [{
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
      "sourceDuration": 60,
      "speed": 1,
      "embeddedAudioMuted": true,
      "speedCurve": {
        "keys": [
          { "frame": 0, "speed": 4.0, "ease": "smooth" },
          { "frame": 9, "speed": 0.45 },
          { "frame": 21, "speed": 0.45, "ease": "smooth" },
          { "frame": 30, "speed": 4.0 }
        ]
      },
      "motionBlur": {
        "shutterDegrees": 180,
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

#[test]
fn renders_speed_curve_optical_flow_and_vector_blur_frames() {
    let gpu = Gpu::new(false).expect("GPU");
    let importer = Importer::new(&gpu).expect("importer");
    let project = Project::parse(PROJECT).expect("parse smooth project");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let videos = Videos::new(
        &gpu.device,
        &gpu.queue,
        &importer,
        HashMap::from([("m".into(), clip)]),
    );
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format);
    let retime = RetimePasses::new(format);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
    let orig = |m: &str| videos.original_path(m);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: Some(&orig),
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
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

    // Frame 1 hits fast ramp (RSMB multi-sample shutter blur); frame 15 hits slow-mo hold (OpticalFlow interpolation + blur).
    for frame in [1_i64, 15_i64] {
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
        gpu.queue.submit([encoder.finish()]);
        videos.retire(&gpu.queue);
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
}
