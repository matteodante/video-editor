#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::playback::{Playback, ProjectSetup, live_threads};
use editor_engine::schedule::Request;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct StressSlots {
    targets: Vec<(wgpu::Texture, u64, bool)>,
}

impl StressSlots {
    fn new(gpu: &Gpu, count: usize, width: u32, height: u32) -> Self {
        let targets = (0..count)
            .map(|_| {
                let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("stress slot"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                (texture, 0, false)
            })
            .collect();
        Self { targets }
    }
}

impl FramePresenter for StressSlots {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Bgra8Unorm
    }

    fn size(&self) -> (u32, u32) {
        (256, 144)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.targets.iter().position(|t| !t.2)?;
        let entry = &mut self.targets[slot];
        entry.1 += 1;
        entry.2 = true;
        Some(Target {
            slot,
            generation: entry.1,
            texture: entry.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<(usize, u64), PresentError> {
        Ok((slot, self.targets[slot].1))
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let entry = &mut self.targets[slot];
        if entry.1 != generation || !entry.2 {
            return Err(PresentError(format!(
                "slot {slot} round {generation} not held"
            )));
        }
        entry.2 = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.targets[slot].2 = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.targets.iter().filter(|t| t.2).count()
    }
}

#[test]
fn plays_across_six_distinct_clip_cuts_with_retime_and_adjustment_layer_without_leaks() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    assert!(fixture.is_file(), "missing test fixture");

    let temp_dir = std::env::temp_dir().join(format!("editor-cut-stress-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).expect("create temp stress media dir");

    let mut files = HashMap::new();
    let mut items_json = Vec::new();
    const CLIPS: usize = 6;
    const CLIP_FRAMES: usize = 20;
    const TOTAL_FRAMES: usize = CLIPS * CLIP_FRAMES;

    for i in 0..CLIPS {
        let media_id = format!("m_{i}");
        let clip_copy = temp_dir.join(format!("clip_{i}.mp4"));
        std::fs::copy(&fixture, &clip_copy).expect("copy fixture clip");
        files.insert(media_id.clone(), clip_copy);
        let from = i * CLIP_FRAMES;
        let source_start = (i * 10) % 50;
        items_json.push(format!(
            r#"{{
                "id": "shot-{i}",
                "trackId": "v1",
                "from": {from},
                "durationInFrames": {CLIP_FRAMES},
                "type": "video",
                "mediaId": "{media_id}",
                "sourceWidth": 256,
                "sourceHeight": 144,
                "sourceFps": 30,
                "sourceStart": {source_start},
                "sourceDuration": 90,
                "embeddedAudioMuted": true,
                "speed": 1.15,
                "speedCurve": {{
                    "keys": [
                        {{ "frame": 0, "speed": 1.4, "ease": "smooth" }},
                        {{ "frame": 10, "speed": 0.75, "ease": "smooth" }},
                        {{ "frame": 20, "speed": 1.3 }}
                    ]
                }},
                "motionBlur": {{
                    "shutterDegrees": 180,
                    "smoothSlowMotion": "optical-flow",
                    "flowDetail": "normal",
                    "flowEdges": "mix"
                }},
                "transform": {{ "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 }}
            }}"#
        ));
    }

    items_json.push(format!(
        r#"{{
            "id": "adj-grade",
            "trackId": "v2",
            "from": 0,
            "durationInFrames": {TOTAL_FRAMES},
            "type": "adjustment",
            "effects": [
                {{ "id": "fx-cw", "enabled": true, "effect": {{ "type": "gpu-effect", "gpuEffectType": "gpu-color-wheels", "params": {{ "exposure": 0.05, "contrast": 1.05 }} }} }},
                {{ "id": "fx-vig", "enabled": true, "effect": {{ "type": "gpu-effect", "gpuEffectType": "gpu-vignette", "params": {{ "amount": 0.25 }} }} }},
                {{ "id": "fx-grain", "enabled": true, "effect": {{ "type": "gpu-effect", "gpuEffectType": "gpu-grain", "params": {{ "amount": 0.1 }} }} }}
            ]
        }}"#
    ));

    let project_json = format!(
        r##"{{
            "schemaVersion": "2.1",
            "id": "clip-cut-stress",
            "name": "Clip Cut Stress",
            "metadata": {{ "width": 256, "height": 144, "fps": 60, "backgroundColor": "#06080c" }},
            "timeline": {{
                "tracks": [
                    {{ "id": "v2", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }},
                    {{ "id": "v1", "kind": "video", "visible": true, "solo": false, "order": 1, "items": [] }}
                ],
                "items": [{}],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }}
        }}"##,
        items_json.join(",")
    );

    let project = Project::parse(&project_json).expect("parse stress project");
    let gpu = Gpu::new(false).expect("gpu");
    let presenter = StressSlots::new(&gpu, 8, 256, 144);
    let (tx, rx) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project,
            files,
            pictures: HashMap::new(),
            size: Some((256, 144)),
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |delivered| {
            let _ = tx.send((delivered.n, delivered.request, delivered.frame));
        },
    )
    .expect("spawn stress playback");

    let play_req = playback.request(Request::Play { from: 0 }).expect("play");
    let mut presented = Vec::with_capacity(TOTAL_FRAMES);
    let started = Instant::now();
    while presented.len() < TOTAL_FRAMES {
        let remaining = Duration::from_secs(30).saturating_sub(started.elapsed());
        let (n, req, (slot, generation)) = rx
            .recv_timeout(remaining)
            .expect("stress playback frame within timeout");
        if req == play_req {
            presented.push(n);
        }
        playback.release(slot, generation);
    }

    assert_eq!(presented.first().copied(), Some(0));
    assert_eq!(presented.last().copied(), Some(TOTAL_FRAMES - 1));
    assert!(
        playback.failure().is_none(),
        "unexpected engine failure: {:?}",
        playback.failure()
    );
    assert_eq!(playback.release_errors(), 0);
    assert!(
        playback.total_reseeks() <= CLIPS * 2 + 2,
        "too many reseeks across clip cuts: {}",
        playback.total_reseeks()
    );

    drop(playback);
    let _ = std::fs::remove_dir_all(&temp_dir);
    assert_eq!(live_threads(), 0);
    assert_eq!(editor_media::decode::live_decoders(), 0);
    assert_eq!(editor_gpu::interop::live_leases(), 0);
}
