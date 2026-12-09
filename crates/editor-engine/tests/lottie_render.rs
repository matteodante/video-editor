#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
};
use editor_engine::playback::{Delivered, Playback, ProjectSetup};
use editor_engine::schedule::Request;
use editor_gpu::device::Gpu;
use editor_gpu::viewport::{FramePresenter, PresentError, Target};
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

const W: u32 = 256;
const H: u32 = 144;
const RING: usize = 3;
const WAIT: Duration = Duration::from_secs(10);
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const MOVING_SQUARE_LOTTIE: &str = r#"{
  "v": "5.7.4",
  "fr": 30,
  "ip": 0,
  "op": 30,
  "w": 128,
  "h": 128,
  "layers": [
    {
      "ddd": 0,
      "ind": 1,
      "ty": 4,
      "sr": 1,
      "ks": {
        "o": { "a": 0, "k": 100 },
        "r": { "a": 0, "k": 0 },
        "p": {
          "a": 1,
          "k": [
            { "t": 0, "s": [24, 64, 0] },
            { "t": 29, "s": [104, 64, 0] }
          ]
        },
        "a": { "a": 0, "k": [0, 0, 0] },
        "s": { "a": 0, "k": [100, 100, 100] }
      },
      "ao": 0,
      "ip": 0,
      "op": 30,
      "st": 0,
      "bm": 0,
      "shapes": [
        {
          "ty": "gr",
          "it": [
            {
              "ty": "rc",
              "d": 1,
              "s": { "a": 0, "k": [32, 32] },
              "p": { "a": 0, "k": [0, 0] },
              "r": { "a": 0, "k": 0 }
            },
            {
              "ty": "fl",
              "c": { "a": 0, "k": [1, 0, 0, 1] },
              "o": { "a": 0, "k": 100 },
              "r": 1
            },
            {
              "ty": "tr",
              "p": { "a": 0, "k": [0, 0] },
              "a": { "a": 0, "k": [0, 0] },
              "s": { "a": 0, "k": [100, 100] },
              "r": { "a": 0, "k": 0 },
              "o": { "a": 0, "k": 100 }
            }
          ]
        }
      ]
    }
  ]
}"#;

const LOTTIE_PROJECT: &str = r##"{
  "schemaVersion": "2.1",
  "id": "lottie-render-test",
  "name": "Lottie Render Test",
  "metadata": { "width": 256, "height": 144, "fps": 30, "backgroundColor": "#000000" },
  "timeline": {
    "tracks": [
      { "id": "track-0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }
    ],
    "items": [
      {
        "id": "lottie-0",
        "trackId": "track-0",
        "from": 0,
        "durationInFrames": 30,
        "type": "lottie",
        "mediaId": "lot-1",
        "sourceWidth": 128,
        "sourceHeight": 128,
        "totalFrames": 30,
        "frameRate": 30,
        "speed": 1,
        "loop": true,
        "transform": { "x": 0, "y": 0, "width": 128, "height": 128, "rotation": 0, "opacity": 1 }
      }
    ],
    "transitions": [],
    "keyframes": [],
    "compositions": []
  }
}"##;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Drawing,
    Held,
}

struct Readback {
    slots: Vec<(wgpu::Texture, u64, State)>,
    queue: wgpu::Queue,
}

impl Readback {
    fn new(gpu: &Gpu) -> Self {
        let slots = (0..RING)
            .map(|_| {
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("lottie readback slot"),
                    size: wgpu::Extent3d {
                        width: W,
                        height: H,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                (t, 0, State::Free)
            })
            .collect();
        Self {
            slots,
            queue: gpu.queue.clone(),
        }
    }
}

struct Read {
    slot: usize,
    generation: u64,
    pixels: Vec<u8>,
}

impl FramePresenter for Readback {
    type Delivery = Read;

    fn format(&self) -> wgpu::TextureFormat {
        FORMAT
    }

    fn size(&self) -> (u32, u32) {
        (W, H)
    }

    fn acquire(&mut self) -> Option<Target> {
        let slot = self.slots.iter().position(|s| s.2 == State::Free)?;
        let s = &mut self.slots[slot];
        s.1 += 1;
        s.2 = State::Drawing;
        Some(Target {
            slot,
            generation: s.1,
            texture: s.0.clone(),
        })
    }

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<Read, PresentError> {
        let texture = &self.slots[slot].0;
        let row = W * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lottie readback"),
            size: u64::from(row * H),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(H),
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| PresentError(e.to_string()))?;
        let pixels = slice.get_mapped_range().expect("mapped").to_vec();
        self.slots[slot].2 = State::Held;
        Ok(Read {
            slot,
            generation: self.slots[slot].1,
            pixels,
        })
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        let s = &mut self.slots[slot];
        if s.1 != generation || s.2 != State::Held {
            return Err(PresentError(format!(
                "slot {slot} round {generation} not held"
            )));
        }
        s.2 = State::Free;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.slots[slot].2 = State::Free;
        Ok(())
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.2 == State::Held).count()
    }
}

fn red_pixel_stats(pixels: &[u8]) -> (usize, f64) {
    let mut count = 0usize;
    let mut sum_x = 0.0f64;
    for y in 0..H {
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            let r = pixels[idx];
            let g = pixels[idx + 1];
            let b = pixels[idx + 2];
            if r > 180 && g < 60 && b < 60 {
                count += 1;
                sum_x += f64::from(x);
            }
        }
    }
    let mean_x = if count > 0 { sum_x / count as f64 } else { 0.0 };
    (count, mean_x)
}

#[test]
fn playback_renders_lottie_frames_with_distinct_motion() {
    let gpu = Gpu::new(false).expect("GPU");
    let presenter = Readback::new(&gpu);
    let pid = std::process::id();
    let lottie_path = std::env::temp_dir().join(format!("dcs_lottie_playback_{pid}.json"));
    fs::write(&lottie_path, MOVING_SQUARE_LOTTIE).expect("write lottie fixture");

    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(LOTTIE_PROJECT).expect("parse lottie project"),
            files: HashMap::from([("lot-1".into(), lottie_path.clone())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("spawn playback");

    let seek_pixels = |n: usize| -> Vec<u8> {
        playback.request(Request::Seek(n)).expect("seek");
        let delivered = frames
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("no frame {n} within {WAIT:?}: {:?}", playback.failure()));
        assert_eq!(delivered.n, n);
        let px = delivered.frame.pixels.clone();
        playback.release(delivered.frame.slot, delivered.frame.generation);
        px
    };

    let f0 = seek_pixels(0);
    let f15 = seek_pixels(15);
    let f0_again = seek_pixels(0);

    assert_eq!(playback.failure(), None);
    let (red0, cx0) = red_pixel_stats(&f0);
    let (red15, cx15) = red_pixel_stats(&f15);
    assert!(
        red0 > 400,
        "frame 0 should render red square, got {red0} red pixels"
    );
    assert!(
        red15 > 400,
        "frame 15 should render red square, got {red15} red pixels"
    );
    assert_ne!(f0, f15, "frame 0 and frame 15 must produce distinct pixels");
    assert!(
        cx15 > cx0 + 20.0,
        "square must move right between frame 0 (cx={cx0:.1}) and frame 15 (cx={cx15:.1})"
    );
    assert_eq!(
        f0, f0_again,
        "re-seeking frame 0 must produce identical pixels"
    );

    let _ = fs::remove_file(&lottie_path);
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn export_renders_lottie_frames_to_video() {
    let gpu = Gpu::new(false).expect("GPU");
    let pid = std::process::id();
    let lottie_path = std::env::temp_dir().join(format!("dcs_lottie_export_{pid}.json"));
    let out_path = std::env::temp_dir().join(format!("dcs_lottie_export_{pid}.mp4"));
    fs::write(&lottie_path, MOVING_SQUARE_LOTTIE).expect("write lottie fixture");
    let _ = fs::remove_file(&out_path);

    let project = Project::parse(LOTTIE_PROJECT).expect("parse lottie project");
    let files = HashMap::from([("lot-1".into(), lottie_path.clone())]);
    let opts = ExportOptions {
        codec: ExportCodec::H264,
        audio_codec: ExportAudioCodec::None,
        bits_per_pixel: 0.25,
        bit_rate: None,
        audio_bit_rate: 192_000,
        size: None,
    };
    let cancel = AtomicBool::new(false);
    let summary = export_project_with_options(
        &gpu,
        &project,
        files,
        0..20,
        &out_path,
        &opts,
        &cancel,
        |_| {},
    )
    .expect("export with Lottie layer must succeed");
    assert_eq!(summary.frames, 20);
    assert!(summary.bytes > 0);

    let probed = editor_media::probe::probe_media(&out_path).expect("probe exported video");
    assert_eq!(probed.width, W);
    assert_eq!(probed.height, H);

    let _ = fs::remove_file(&out_path);
    let _ = fs::remove_file(&lottie_path);
}

#[test]
fn playback_renders_dotlottie_archive_frames() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let gpu = Gpu::new(false).expect("GPU");
    let presenter = Readback::new(&gpu);
    let pid = std::process::id();
    let archive_path = std::env::temp_dir().join(format!("dcs_lottie_archive_{pid}.lottie"));
    {
        let file = fs::File::create(&archive_path).expect("create .lottie");
        let mut zip = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zip.start_file("manifest.json", opts).expect("manifest");
        zip.write_all(
            br#"{"version":"2","initial":{"animation":"sq"},"animations":[{"id":"sq"}]}"#,
        )
        .expect("write manifest");
        zip.start_file("a/sq.json", opts).expect("anim");
        zip.write_all(MOVING_SQUARE_LOTTIE.as_bytes())
            .expect("write anim");
        zip.finish().expect("finish zip");
    }

    let (tx, frames) = mpsc::channel::<Delivered<Read>>();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(LOTTIE_PROJECT).expect("parse lottie project"),
            files: HashMap::from([("lot-1".into(), archive_path.clone())]),
            pictures: HashMap::new(),
            size: None,
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |frame| {
            let _ = tx.send(frame);
        },
    )
    .expect("spawn playback");

    let seek_pixels = |n: usize| -> Vec<u8> {
        playback.request(Request::Seek(n)).expect("seek");
        let delivered = frames
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("no frame {n} within {WAIT:?}: {:?}", playback.failure()));
        let px = delivered.frame.pixels.clone();
        playback.release(delivered.frame.slot, delivered.frame.generation);
        px
    };

    let f0 = seek_pixels(0);
    let f15 = seek_pixels(15);

    assert_eq!(playback.failure(), None);
    let (red0, cx0) = red_pixel_stats(&f0);
    let (red15, cx15) = red_pixel_stats(&f15);
    assert!(red0 > 400, "dotLottie frame 0 red pixels={red0}");
    assert!(red15 > 400, "dotLottie frame 15 red pixels={red15}");
    assert!(
        cx15 > cx0 + 20.0,
        "dotLottie square moved cx0={cx0:.1} -> cx15={cx15:.1}"
    );

    let _ = fs::remove_file(&archive_path);
}
