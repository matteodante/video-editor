//! A stabilized clip is reframed to the composition it is placed in, not to the project around it.

use editor_core::project::Project;
use editor_engine::retime::RetimePasses;
use editor_engine::scene::{
    ClipStageProvider, FrameDrawer, StageOutput, VideoKit, VideoStageRequest, place,
};
use editor_engine::video::Videos;
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::pool::TexturePool;
use editor_gpu::working::WorkingFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Default)]
struct AskedSizes(Mutex<Vec<(u32, u32)>>);

impl ClipStageProvider for AskedSizes {
    fn apply_video_stage(
        &self,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _encoder: &mut wgpu::CommandEncoder,
        _pool: &TexturePool,
        _format: wgpu::TextureFormat,
        _source_texture: &wgpu::Texture,
        req: &VideoStageRequest<'_>,
    ) -> Result<StageOutput, String> {
        self.0
            .lock()
            .map_err(|e| e.to_string())?
            .push(req.project_size);
        Ok(None)
    }
}

const CLIP: &str = r##""trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
  "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1,
  "stabilization":{"enabled":true,"method":"Default"}"##;
const CLIP_FULL: &str = r##""trackId":"t0","from":0,"durationInFrames":30,"type":"video","mediaId":"m",
  "sourceWidth":256,"sourceHeight":144,"sourceFps":30,"sourceStart":0,"sourceDuration":60,"speed":1,
  "stabilization":{"enabled":true,"method":"Default","keepFullFrame":true}"##;
const TRACKS: &str = r##"[{"id":"t0","kind":"video","visible":true,"order":0,"items":[]}]"##;

/// A 320x180 project showing a 90x160 composition with one stabilized clip.
fn nested_with_clip(clip_json: &str, motion_blur: &str, layer: &str) -> Result<Project, String> {
    Project::parse(&format!(
        r##"{{"schemaVersion":"2.1","id":"p","name":"p",
          "metadata":{{"width":320,"height":180,"fps":30,"backgroundColor":"#000000"}},
          "timeline":{{"tracks":{TRACKS},
            "items":[{{"id":"tall","trackId":"t0","from":0,"durationInFrames":30,"type":"composition",
              "compositionId":"c","compositionWidth":90,"compositionHeight":160,
              "transform":{{"x":0,"y":0,"width":90,"height":160,"rotation":0,"opacity":1}}{layer}}}],
            "transitions":[],"keyframes":[],
            "compositions":[{{"id":"c","name":"c","fps":30,"width":90,"height":160,"durationInFrames":30,
              "tracks":{TRACKS},"items":[{{"id":"shaky",{clip_json}{motion_blur}}}],"transitions":[],"keyframes":[]}}]}}}}"##
    ))
    .map_err(|e| e.to_string())
}

fn nested(motion_blur: &str, layer: &str) -> Result<Project, String> {
    nested_with_clip(CLIP, motion_blur, layer)
}

#[test]
fn a_nested_stabilized_clip_is_reframed_to_its_composition() -> Result<(), String> {
    let gpu = Gpu::new(true).expect("gpu");
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let media = HashMap::from([("m".to_owned(), clip.clone())]);
    let three_d = r##","transform3d":{"is3d":true,"position":[0,0,0],"rotation":[0,20,0],"scale":[100,100,100],"anchor":[0,0,0],"orientation":[0,0,0]}"##;
    let blur = r##","motionBlur":{"shutterDegrees":180}"##;

    for (case, project) in [
        ("flat", nested("", "")?),
        ("retimed", nested(blur, "")?),
        ("3D", nested("", three_d)?),
    ] {
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media.clone());
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let retime = RetimePasses::new(WorkingFormat::Float16);
        let asked = AskedSizes::default();
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
        let original = |_: &str| Some(clip.clone());
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: None,
            original_path: Some(&original),
            resolved_path: None,
            stages: Some(&asked),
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
        drawer.layers(&mut encoder, 12).map(|_| ()).expect(case);
        drop(encoder);
        videos.abandon();
        let sizes = asked.0.into_inner().unwrap();
        assert!(
            !sizes.is_empty() && sizes.iter().all(|s| *s == (90, 160)),
            "{case}: {sizes:?}"
        );
    }

    let warmed = nested("", "")?.stabilized_clips();
    assert_eq!(warmed.len(), 1);
    assert_eq!(
        warmed[0].2,
        (90, 160),
        "the prewarmed stabilizer is the one drawn"
    );

    // With keepFullFrame=true, draw (flat/retimed/3D) and prewarm must all agree on (0, 0).
    for (case, project) in [
        ("full-flat", nested_with_clip(CLIP_FULL, "", "")?),
        ("full-retimed", nested_with_clip(CLIP_FULL, blur, "")?),
        ("full-3D", nested_with_clip(CLIP_FULL, "", three_d)?),
    ] {
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, media.clone());
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let retime = RetimePasses::new(WorkingFormat::Float16);
        let asked = AskedSizes::default();
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.frame(e, l, m, s);
        let original = |_: &str| Some(clip.clone());
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: None,
            original_path: Some(&original),
            resolved_path: None,
            stages: Some(&asked),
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
        drawer.layers(&mut encoder, 12).map(|_| ()).expect(case);
        drop(encoder);
        videos.abandon();
        let sizes = asked.0.into_inner().unwrap();
        assert!(
            !sizes.is_empty() && sizes.iter().all(|s| *s == (0, 0)),
            "{case}: {sizes:?}"
        );
    }
    let warmed_full = nested_with_clip(CLIP_FULL, "", "")?.stabilized_clips();
    assert_eq!(warmed_full.len(), 1);
    assert_eq!(
        warmed_full[0].2,
        (0, 0),
        "keepFullFrame prewarm size must match draw size (0, 0)"
    );
    Ok(())
}
