//! A project's engine opened and closed again and again (M2's lifecycle): once a playback is dropped, its threads have
//! ended, its decoders are closed, its frames' leases are back, and the GPU memory it took is given back (the same after
//! the fifth close as after the first). One test in its own binary: the counters are the process's.

use editor_core::project::Project;
use editor_engine::playback::{Delivered, Playback, ProjectSetup, live_threads};
use editor_engine::schedule::Request;
use editor_gpu::device::{Gpu, allocated_bytes};
use editor_gpu::interop::live_leases;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use editor_media::decode::live_decoders;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(10);

const PROJECT: &str = r##"{"schemaVersion": 15, "id": "p", "name": "p",
  "metadata": {"width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000"},
  "timeline": {"tracks": [{"id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
    "items": [{"id": "v", "trackId": "track-0", "from": 0, "durationInFrames": 60, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 60, "speed": 1,
      "transform": {"x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1}},
      {"id": "w", "trackId": "track-0", "from": 60, "durationInFrames": 30, "type": "video", "mediaId": "m",
      "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30, "sourceStart": 10, "sourceDuration": 50, "speed": 1}],
    "transitions": [], "keyframes": [], "compositions": []}}"##;

/// Targets that are handed over and given back at once.
struct Slots {
    targets: Vec<(wgpu::Texture, u64, bool)>,
}

impl FramePresenter for Slots {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Rgba8Unorm
    }

    fn size(&self) -> (u32, u32) {
        (256, 144)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.targets.iter().position(|t| !t.2)?;
        let t = &mut self.targets[slot];
        t.1 += 1;
        t.2 = true;
        Some(Target {
            slot,
            generation: t.1,
            texture: t.0.clone(),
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
        let t = &mut self.targets[slot];
        if t.1 != generation || !t.2 {
            return Err(PresentError(format!(
                "slot {slot} round {generation} not out"
            )));
        }
        t.2 = false;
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

fn open_play_close(clip: &Path) {
    let gpu = Gpu::new(false).expect("the GPU");
    let targets = (0..3)
        .map(|_| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("slot"),
                size: wgpu::Extent3d {
                    width: 256,
                    height: 144,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            (t, 0, false)
        })
        .collect();
    let (tx, frames) = mpsc::channel::<Delivered<(usize, u64)>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(PROJECT).expect("the project"),
            files: HashMap::from([("m".into(), clip.to_path_buf())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
        },
        Slots { targets },
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("the playback");
    assert_eq!(live_threads(), 2, "two threads while it is open");
    playback.request(Request::Play { from: 50 }).expect("play");
    // across the cut at 60, into the second clip's reader
    for _ in 0..20 {
        let f = frames.recv_timeout(WAIT).expect("a frame");
        playback.release(f.frame.0, f.frame.1);
    }
    playback.request(Request::Seek(5)).expect("seek");
    let f = frames.recv_timeout(WAIT).expect("the still");
    playback.release(f.frame.0, f.frame.1);
    assert_eq!(playback.failure(), None);
    // closed in the middle of making more (a play, its ring full)
    playback
        .request(Request::Play { from: 0 })
        .expect("play again");
    std::thread::sleep(Duration::from_millis(50));
    drop(playback);
}

#[test]
fn a_closed_project_leaves_nothing_behind() {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    let watcher = Gpu::new(false).expect("the GPU");
    let leases = live_leases();
    let mut memory = Vec::new();
    for round in 0..5 {
        open_play_close(&clip);
        assert_eq!(live_threads(), 0, "round {round}: the threads joined");
        assert_eq!(live_decoders(), 0, "round {round}: the decoders closed");
        assert_eq!(live_leases(), leases, "round {round}: every lease back");
        watcher
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        if let Some(bytes) = allocated_bytes(&watcher.device) {
            memory.push(bytes);
        }
    }
    // the GPU memory after each close: no growth from the first close to the last (Metal's count; none elsewhere yet)
    if let (Some(first), Some(last)) = (memory.first(), memory.last()) {
        assert!(
            *last <= first + (8 << 20),
            "GPU memory after each close: {memory:?}"
        );
    }
}
