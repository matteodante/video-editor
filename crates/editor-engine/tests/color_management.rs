#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A colour-managed project (`metadata.colorManagement`) on the GPU against OpenColorIO on the CPU: the baked LUTs
//! read as their lattice does and as the transform they bake, a managed frame is its colours through the input and
//! output transforms, HDR export writes tagged 10-bit HEVC holding the HDR view's codes, and a project without colour
//! management draws its colours untouched.

use editor_color::{Config, ConfigSource, STUDIO_CONFIG, Shaper};
use editor_core::project::ColorManagement;
use editor_engine::api::EngineApi;
use editor_engine::color_kit::{ColorKit, HLG_DISPLAY, LUT_SIZE, OutputTarget, PQ_DISPLAY};
#[cfg(target_os = "macos")]
use editor_engine::export::{ExportAudioCodec, ExportCodec, ExportHdr, ExportOptions};
use editor_gpu::device::Gpu;
use serde_json::json;
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicBool;
use wgpu::util::DeviceExt;

const W: u32 = 64;
const H: u32 = 36;
const FILL: [u8; 3] = [0xd9, 0x4f, 0x3a];
const BACKGROUND: [u8; 3] = [0x20, 0x50, 0xa0];

fn studio() -> Config {
    Config::load(&ConfigSource::parse(STUDIO_CONFIG).unwrap()).unwrap()
}

fn aces() -> ColorManagement {
    ColorManagement::aces()
}

fn settings_json(color: &ColorManagement) -> serde_json::Value {
    json!({
        "config": color.config, "workingSpace": color.working_space, "display": color.display,
        "view": color.view, "hdrView": color.hdr_view,
    })
}

/// A red rectangle over the left half of a blue canvas, or `items` instead.
fn project(
    color: Option<&ColorManagement>,
    media: serde_json::Value,
    items: serde_json::Value,
) -> String {
    let mut metadata = json!({ "width": W, "height": H, "fps": 30, "backgroundColor": "#2050a0" });
    if let Some(color) = color {
        metadata["workingFormat"] = json!("float32");
        metadata["colorManagement"] = settings_json(color);
    }
    json!({
        "schemaVersion": "2.1", "id": "cm", "name": "cm", "metadata": metadata, "media": media,
        "timeline": {
            "tracks": [{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false,
                "solo": false, "volume": 0, "items": [] }],
            "items": items, "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string()
}

fn rectangle() -> serde_json::Value {
    json!([{ "id": "rect", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
        "shapeType": "rectangle", "fillColor": "#d94f3a",
        "transform": { "x": -(W as f64) / 4.0, "y": 0, "width": W / 2, "height": H, "rotation": 0, "opacity": 1 } }])
}

fn codes(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|c| f32::from(c) / 255.0)
}

/// `rgb` (display codes) through OpenColorIO on the CPU: into the working space, then out through `display` and
/// `view`.
fn cpu_pipeline(config: &Config, rgb: [f32; 3], display: &str, view: &str) -> [f32; 3] {
    let color = aces();
    let mut px = [rgb];
    config
        .processor("sRGB - Display", &color.working_space)
        .unwrap()
        .apply(&mut px)
        .unwrap();
    config
        .display_view(&color.working_space, display, view)
        .unwrap()
        .apply(&mut px)
        .unwrap();
    px[0]
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 3] {
    let at = ((y * W + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2]]
}

fn assert_close_u8(got: [u8; 3], want: [f32; 3], tolerance: f32, what: &str) {
    for c in 0..3 {
        let w = want[c] * 255.0;
        assert!(
            (f32::from(got[c]) - w).abs() <= tolerance,
            "{what} channel {c}: got {got:?}, want {:?}",
            want.map(|v| v * 255.0)
        );
    }
}

/// Renders `values` (one texel each) through the kit's transform for `target`, as `Rgba32Float`.
fn gpu_output(
    gpu: &Gpu,
    kit: &ColorKit,
    values: &[[f32; 3]],
    target: OutputTarget,
) -> Vec<[f32; 3]> {
    let width = values.len() as u32;
    let texels: Vec<f32> = values
        .iter()
        .flat_map(|v| [v[0], v[1], v[2], 1.0])
        .collect();
    let bytes: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
    let extent = wgpu::Extent3d {
        width,
        height: 1,
        depth_or_array_layers: 1,
    };
    let src = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("scene values"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &bytes,
    );
    let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("display values"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let row = (width * 16).next_multiple_of(256);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let view = src.create_view(&Default::default());
    kit.to_target(&gpu.device, &gpu.queue, &mut encoder, &view, &dst, target)
        .unwrap();
    encoder.copy_texture_to_buffer(
        dst.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(1),
            },
        },
        extent,
    );
    gpu.queue.submit([encoder.finish()]);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap();
    let floats: Vec<f32> = data[..(width * 16) as usize]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    floats
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| [p[0], p[1], p[2]])
        .collect()
}

#[test]
fn the_gpu_lut_reads_as_its_lattice_and_as_the_transform_it_bakes() {
    let gpu = Gpu::new(false).expect("GPU");
    let color = aces();
    let kit = ColorKit::new(&gpu.device, &color).unwrap();
    // Every ordering of three distinct channels (one per tetrahedron of a cell), black, mid grey, white, a value past
    // the lattice's top (256), a negative channel, and values on and between the lattice's low points.
    let mut values = Vec::new();
    for [a, b, c] in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let v = [0.02f32, 0.5, 3.0];
        values.push([v[a], v[b], v[c]]);
    }
    values.extend([
        [0.0, 0.0, 0.0],
        [0.18, 0.18, 0.18],
        [1.0, 1.0, 1.0],
        [300.0, 0.1, 5.0],
        [-0.5, 0.2, 0.2],
        [1.0e-5, 4.0e-5, 2.0e-4],
        [12.0, 0.7, 0.05],
    ]);
    let config = studio();
    for (target, display, view) in [
        (
            OutputTarget::Sdr,
            color.display.as_str(),
            color.view.as_str(),
        ),
        (OutputTarget::Pq, PQ_DISPLAY, color.hdr_view.as_str()),
        (OutputTarget::Hlg, HLG_DISPLAY, color.hdr_view.as_str()),
    ] {
        let processor = config
            .display_view(&color.working_space, display, view)
            .unwrap();
        let lattice = processor.bake(LUT_SIZE, Shaper::SCENE_LINEAR).unwrap();
        let mut exact = values.clone();
        processor.apply(&mut exact).unwrap();
        let got = gpu_output(&gpu, &kit, &values, target);
        let (mut worst_grey, mut worst_colour) = (0f32, 0f32);
        for (i, v) in values.iter().enumerate() {
            let want = lattice.sample(*v);
            for c in 0..3 {
                assert!(
                    (got[i][c] - want[c]).abs() < 2e-5,
                    "{target:?} {v:?} channel {c}: GPU {} lattice {}",
                    got[i][c],
                    want[c]
                );
                let off = (got[i][c] - exact[i][c]).abs();
                if v[0] == v[1] && v[1] == v[2] {
                    worst_grey = worst_grey.max(off);
                } else if v.iter().all(|x| (0.0..=256.0).contains(x)) {
                    worst_colour = worst_colour.max(off);
                }
            }
        }
        // The lattice against the transform itself, on values inside its range: the baked transform's own error.
        // Greys sit on the lattice's neutral axis and read close; strongly saturated scene colours, where the ACES
        // 2.0 gamut mapper bends fastest between lattice points, read up to 0.023 off (measured; 0.039 at worst
        // over a 41³ cube of sRGB colours brought into ACEScg).
        assert!(
            worst_grey < 1e-3,
            "{target:?}: greys {worst_grey} from OpenColorIO"
        );
        assert!(
            worst_colour < 0.03,
            "{target:?}: colours {worst_colour} from OpenColorIO"
        );
        eprintln!("{target:?}: greys {worst_grey}, colours {worst_colour} from OpenColorIO");
    }
}

#[test]
fn a_colour_managed_frame_is_its_colours_through_the_input_and_output_transforms() {
    let gpu = Gpu::new(false).expect("GPU");
    let plain = EngineApi::open(&project(None, json!({}), rectangle()), HashMap::new()).unwrap();
    let (w, h, off) = plain.render_frame_rgba(&gpu, 0, false).unwrap();
    assert_eq!((w, h), (W, H));
    // Without colour management the colours are drawn as they are.
    assert_eq!(pixel(&off, W / 4, H / 2), FILL);
    assert_eq!(pixel(&off, 3 * W / 4, H / 2), BACKGROUND);

    let color = aces();
    let managed = EngineApi::open(
        &project(Some(&color), json!({}), rectangle()),
        HashMap::new(),
    )
    .unwrap();
    let (_, _, on) = managed.render_frame_rgba(&gpu, 0, false).unwrap();
    let config = studio();
    let (display, view) = (color.display.as_str(), color.view.as_str());
    assert_close_u8(
        pixel(&on, W / 4, H / 2),
        cpu_pipeline(&config, codes(FILL), display, view),
        2.0,
        "fill",
    );
    assert_close_u8(
        pixel(&on, 3 * W / 4, H / 2),
        cpu_pipeline(&config, codes(BACKGROUND), display, view),
        2.0,
        "background",
    );
    assert_ne!(
        pixel(&on, W / 4, H / 2),
        FILL,
        "the ACES view changes the colour"
    );
}

#[cfg(target_os = "macos")]
fn export(
    api: &EngineApi,
    out: &Path,
    hdr: Option<ExportHdr>,
    codec: ExportCodec,
) -> Result<(), String> {
    let gpu = Gpu::new(false).expect("GPU");
    let options = ExportOptions {
        codec,
        audio_codec: ExportAudioCodec::None,
        bits_per_pixel: 1.0,
        bit_rate: None,
        audio_bit_rate: 192_000,
        size: None,
        hdr,
        no_edit_list: false,
    };
    api.export(&gpu, 0..6, out, &options, &AtomicBool::new(false), |_| {})
        .map(|_| ())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("editor-color-management-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[cfg(target_os = "macos")]
#[test]
fn hdr_export_writes_tagged_10_bit_hevc_holding_the_hdr_views_codes() {
    use editor_media::decode::{Backend, VideoDecoder};
    use editor_types::{ColorInfo, Matrix, PixelFormat, Primaries, Range, Transfer};

    let color = aces();
    let config = studio();
    let api = EngineApi::open(
        &project(Some(&color), json!({}), rectangle()),
        HashMap::new(),
    )
    .unwrap();
    for (hdr, transfer, display) in [
        (ExportHdr::Pq, Transfer::Pq, PQ_DISPLAY),
        (ExportHdr::Hlg, Transfer::Hlg, HLG_DISPLAY),
    ] {
        let out = scratch(&format!("{}.mp4", hdr.as_str()));
        export(&api, &out, Some(hdr), ExportCodec::HevcMain10).unwrap();
        let mut decoder = VideoDecoder::open(&out, Backend::VideoToolbox).unwrap();
        let first = decoder.next_frame().unwrap().expect("a decoded frame");
        assert_eq!(first.info.format, PixelFormat::P010);
        assert_eq!(
            first.info.color,
            ColorInfo {
                primaries: Primaries::Bt2020,
                transfer,
                matrix: Matrix::Bt2020Ncl,
                range: Range::Limited,
            }
        );
        drop(first);
        drop(decoder);

        // The file's codes, read back through the same config as the clip of a second colour-managed project and
        // shown on its SDR view, are the CPU pipeline's: fill to the HDR view's codes, those codes back into the
        // working space, out through the SDR view.
        let clip = json!([{ "id": "v", "type": "video", "trackId": "t1", "from": 0, "durationInFrames": 6,
            "mediaId": "hdr", "sourceWidth": W, "sourceHeight": H, "sourceFps": 30, "sourceStart": 0,
            "sourceDuration": 6, "speed": 1,
            "transform": { "x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1 } }]);
        let media = json!({ "hdr": out.to_string_lossy() });
        let reader = EngineApi::open(
            &project(Some(&color), media, clip),
            HashMap::from([("hdr".to_owned(), out.clone())]),
        )
        .unwrap();
        let gpu = Gpu::new(false).expect("GPU");
        let (_, _, frame) = reader.render_frame_rgba(&gpu, 0, false).unwrap();
        for (x, rgb) in [(W / 4, FILL), (3 * W / 4, BACKGROUND)] {
            let mut px = [cpu_pipeline(&config, codes(rgb), display, &color.hdr_view)];
            config
                .processor(display, &color.working_space)
                .unwrap()
                .apply(&mut px)
                .unwrap();
            config
                .display_view(&color.working_space, &color.display, &color.view)
                .unwrap()
                .apply(&mut px)
                .unwrap();
            assert_close_u8(
                pixel(&frame, x, H / 2),
                px[0],
                4.0,
                &format!("{hdr:?} at x {x}"),
            );
        }
        let _ = std::fs::remove_file(&out);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn hdr_export_refuses_an_unmanaged_project_and_8_bit_codecs() {
    let plain = EngineApi::open(&project(None, json!({}), rectangle()), HashMap::new()).unwrap();
    let out = scratch("refused.mp4");
    let err = export(&plain, &out, Some(ExportHdr::Pq), ExportCodec::HevcMain10).unwrap_err();
    assert!(err.contains("colour-managed"), "{err}");
    let managed = EngineApi::open(
        &project(Some(&aces()), json!({}), rectangle()),
        HashMap::new(),
    )
    .unwrap();
    let err = export(&managed, &out, Some(ExportHdr::Hlg), ExportCodec::H264).unwrap_err();
    assert!(err.contains("10-bit HEVC"), "{err}");
}

#[test]
fn colour_management_salts_every_render_node_and_its_absence_salts_none() {
    use editor_core::project::Project;
    use editor_core::render_plan::compile_render_graph;
    let plain = Project::parse(&project(None, json!({}), rectangle())).unwrap();
    let mut managed = plain.clone();
    managed.color_management = Some(aces());
    let hashes = |p: &Project| -> Vec<_> {
        compile_render_graph(p, 0, (W, H), 7, false, &HashMap::new())
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.hash)
            .collect()
    };
    let (off, on) = (hashes(&plain), hashes(&managed));
    assert_eq!(off.len(), on.len());
    assert!(off.iter().zip(&on).all(|(a, b)| a != b));
    let mut back = managed.clone();
    back.color_management = None;
    assert_eq!(hashes(&back), off);
}

#[test]
fn the_engine_refuses_colour_settings_its_config_does_not_hold() {
    use editor_core::commands::{Command, normalize_command_json};
    let mut api = EngineApi::open(&project(None, json!({}), rectangle()), HashMap::new()).unwrap();
    let mut bad = settings_json(&aces());
    bad["view"] = json!("No Such View");
    let cmd: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setProjectMetadata", "colorManagement": bad
    })))
    .unwrap();
    let err = api.apply(cmd, None).unwrap_err();
    assert!(format!("{err:?}").contains("No Such View"), "{err:?}");
    assert_eq!(api.project().color_management, None);
    let good: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setProjectMetadata", "colorManagement": settings_json(&aces())
    })))
    .unwrap();
    api.apply(good, None).unwrap();
    assert_eq!(api.project().color_management, Some(aces()));
}

/// A presenter that reads each delivered slot back as `Rgba16Float` floats.
struct FloatReadback {
    slots: Vec<(wgpu::Texture, u64, bool)>,
    queue: wgpu::Queue,
}

struct FloatFrame {
    slot: usize,
    generation: u64,
    pixels: Vec<[f32; 3]>,
}

fn f16_to_f32(lo: u8, hi: u8) -> f32 {
    let h = u16::from_le_bytes([lo, hi]);
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = f32::from(h & 0x3ff);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

impl editor_gpu::viewport::FramePresenter for FloatReadback {
    type Delivery = FloatFrame;

    fn format(&self) -> wgpu::TextureFormat {
        wgpu::TextureFormat::Rgba16Float
    }

    fn size(&self) -> (u32, u32) {
        (W, H)
    }

    fn acquire(&mut self) -> Option<editor_gpu::viewport::Target> {
        let slot = self.slots.iter().position(|s| !s.2)?;
        let s = &mut self.slots[slot];
        s.1 += 1;
        s.2 = true;
        Some(editor_gpu::viewport::Target {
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
    ) -> Result<FloatFrame, editor_gpu::viewport::PresentError> {
        let texture = &self.slots[slot].0;
        let row = (W * 8).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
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
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| editor_gpu::viewport::PresentError(e.to_string()))?;
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let mut pixels = Vec::with_capacity((W * H) as usize);
        for y in 0..H {
            for x in 0..W {
                let at = (y * row + x * 8) as usize;
                pixels.push([0, 2, 4].map(|o| f16_to_f32(data[at + o], data[at + o + 1])));
            }
        }
        Ok(FloatFrame {
            slot,
            generation: self.slots[slot].1,
            pixels,
        })
    }

    fn release(
        &mut self,
        slot: usize,
        _generation: u64,
    ) -> Result<(), editor_gpu::viewport::PresentError> {
        self.slots[slot].2 = false;
        Ok(())
    }

    fn cancel(&mut self, slot: usize) -> Result<(), editor_gpu::viewport::PresentError> {
        self.slots[slot].2 = false;
        Ok(())
    }

    fn held(&self) -> usize {
        self.slots.iter().filter(|s| s.2).count()
    }
}

#[test]
fn the_hdr_viewport_shows_the_hdr_views_pq_codes_as_extended_srgb_with_mid_grey_matched() {
    use editor_core::project::Project;
    use editor_engine::playback::{Playback, ProjectSetup};
    use editor_engine::schedule::Request;

    let gpu = Gpu::new(false).expect("GPU");
    let color = aces();
    let kit = ColorKit::new(&gpu.device, &color).unwrap();
    // The ACES 2.0 1,000 cd/m² view shows scene mid grey at 14.5 cd/m²; the SDR view at 10% of SDR white.
    let white = kit.hdr_white_nits();
    assert!((white - 145.1).abs() < 1.0, "matched SDR white {white}");

    let slots = (0..3)
        .map(|_| {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hdr slot"),
                size: wgpu::Extent3d {
                    width: W,
                    height: H,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            (texture, 0, false)
        })
        .collect();
    let presenter = FloatReadback {
        slots,
        queue: gpu.queue.clone(),
    };
    let (tx, frames) = std::sync::mpsc::channel();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: Project::parse(&project(Some(&color), json!({}), rectangle())).unwrap(),
            files: HashMap::new(),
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
    .unwrap();
    playback.request(Request::Seek(0)).unwrap();
    let frame = frames
        .recv_timeout(std::time::Duration::from_secs(20))
        .unwrap_or_else(|_| panic!("no frame: {:?}", playback.failure()));

    let config = studio();
    let to_709 = editor_gpu::color::bt2020_to_bt709();
    for (x, rgb) in [(W / 4, FILL), (3 * W / 4, BACKGROUND)] {
        let code = cpu_pipeline(&config, codes(rgb), PQ_DISPLAY, &color.hdr_view);
        let relative =
            code.map(|e| editor_gpu::hdr::pq_eotf(f64::from(e)) * 10_000.0 / f64::from(white));
        let want = to_709.map(|r| {
            editor_gpu::hdr::srgb_encode(
                r[0] * relative[0] + r[1] * relative[1] + r[2] * relative[2],
            )
        });
        let got = frame.frame.pixels[(H / 2 * W + x) as usize];
        for c in 0..3 {
            assert!(
                (f64::from(got[c]) - want[c]).abs() < 0.02 * want[c].abs().max(1.0),
                "x {x} channel {c}: {got:?} against {want:?}"
            );
        }
    }
    playback.release(frame.frame.slot, frame.frame.generation);
    assert_eq!(playback.failure(), None);
}

/// A mid-saturation colour picked once and used as a fill and as a colour parameter.
const PICKED: [u8; 3] = [0xb0, 0x70, 0x3c];
const PICKED_HEX: &str = "#b0703c";

/// Two renders of one picked colour, one painted as a picture and one handed to the GPU as a parameter, match within
/// 2 codes: the input LUT's own error on a colour in range, as the frame test above allows between the GPU and
/// OpenColorIO.
fn assert_same_picked_colour(fill: [u8; 3], parameter: [u8; 3], what: &str) {
    eprintln!("{what}: fill {fill:?}, parameter {parameter:?}");
    for c in 0..3 {
        assert!(
            (i32::from(fill[c]) - i32::from(parameter[c])).abs() <= 2,
            "{what} channel {c}: fill {fill:?}, parameter {parameter:?}"
        );
    }
}

#[test]
fn a_picked_colour_is_the_same_as_a_fill_and_as_a_layer_style_colour() {
    let gpu = Gpu::new(false).expect("GPU");
    // A 24 x 16 card centred on the canvas (x 20..44, y 10..26) with a 6 px Outside stroke of its own colour.
    let card = json!([{ "id": "card", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
        "shapeType": "rectangle", "fillColor": PICKED_HEX,
        "transform": { "x": 0, "y": 0, "width": 24, "height": 16, "rotation": 0, "opacity": 1 },
        "layerStyles": [{ "id": "s", "kind": "stroke", "color": PICKED_HEX, "opacity": 1.0, "size": 6,
            "strokePosition": "outside" }] }]);
    let (fill_at, stroke_at) = ((32, H / 2), (17, H / 2));

    let plain = EngineApi::open(&project(None, json!({}), card.clone()), HashMap::new()).unwrap();
    let (_, _, off) = plain.render_frame_rgba(&gpu, 0, false).unwrap();
    assert_eq!(pixel(&off, fill_at.0, fill_at.1), PICKED);
    assert_eq!(pixel(&off, stroke_at.0, stroke_at.1), PICKED);

    let color = aces();
    let managed = EngineApi::open(&project(Some(&color), json!({}), card), HashMap::new()).unwrap();
    let (_, _, on) = managed.render_frame_rgba(&gpu, 0, false).unwrap();
    let fill = pixel(&on, fill_at.0, fill_at.1);
    assert_close_u8(
        fill,
        cpu_pipeline(&studio(), codes(PICKED), &color.display, &color.view),
        2.0,
        "fill",
    );
    assert_same_picked_colour(fill, pixel(&on, stroke_at.0, stroke_at.1), "stroke");
}

#[test]
fn a_picked_colour_is_the_same_as_a_fill_and_as_a_dip_to_color_transition() {
    let gpu = Gpu::new(false).expect("GPU");
    // Two full-canvas clips of the picked colour, dipping through that same colour across their cut at frame 10:
    // every frame of the transition, its midpoint included, is the colour a solid of it shows.
    let clip = |id: &str, from: i64| {
        json!({ "id": id, "type": "shape", "trackId": "t1", "from": from, "durationInFrames": 10,
            "shapeType": "rectangle", "fillColor": PICKED_HEX,
            "transform": { "x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1 } })
    };
    let color = aces();
    let mut doc: serde_json::Value = serde_json::from_str(&project(
        Some(&color),
        json!({}),
        json!([clip("out", 0), clip("in", 10)]),
    ))
    .unwrap();
    doc["timeline"]["transitions"] = json!([{ "id": "dip", "type": "crossfade",
        "presentation": "dipToColorDissolve", "timing": "linear", "leftClipId": "out", "rightClipId": "in",
        "trackId": "t1", "durationInFrames": 8, "alignment": 0.5,
        "properties": { "color": codes(PICKED) } }]);
    let managed = EngineApi::open(&doc.to_string(), HashMap::new()).unwrap();
    let (_, _, solid) = managed.render_frame_rgba(&gpu, 0, false).unwrap();
    let solid = pixel(&solid, W / 2, H / 2);
    assert_close_u8(
        solid,
        cpu_pipeline(&studio(), codes(PICKED), &color.display, &color.view),
        2.0,
        "solid",
    );
    for frame in 6..=13 {
        let (_, _, dip) = managed.render_frame_rgba(&gpu, frame, false).unwrap();
        assert_same_picked_colour(
            solid,
            pixel(&dip, W / 2, H / 2),
            &format!("dip at frame {frame}"),
        );
    }
}

#[test]
fn a_picked_colour_is_the_same_as_a_fill_and_as_an_effect_colour() {
    let gpu = Gpu::new(false).expect("GPU");
    let color = aces();
    let full_shape = |fill: &str, effects: serde_json::Value| {
        json!([{
            "id": "card", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
            "shapeType": "rectangle", "fillColor": fill,
            "transform": { "x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1 },
            "effects": effects
        }])
    };
    let render_managed = |items: serde_json::Value, keyframes: serde_json::Value| {
        let mut doc: serde_json::Value =
            serde_json::from_str(&project(Some(&color), json!({}), items)).unwrap();
        doc["timeline"]["keyframes"] = keyframes;
        let api = EngineApi::open(&doc.to_string(), HashMap::new()).unwrap();
        let (_, _, rgba) = api.render_frame_rgba(&gpu, 0, false).unwrap();
        rgba
    };

    // Reference: the picked colour painted as a solid fill in the ACEScg project.
    let solid_rgba = render_managed(full_shape(PICKED_HEX, json!([])), json!([]));
    let solid = pixel(&solid_rgba, W / 2, H / 4);
    assert_close_u8(
        solid,
        cpu_pipeline(&studio(), codes(PICKED), &color.display, &color.view),
        2.0,
        "solid fill",
    );

    // 1. gpu-sky (skyColor & horizonColor)
    let sky_rgba = render_managed(
        full_shape(
            "#ffffff",
            json!([{ "id": "fx-sky", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-sky",
                "params": {
                    "skyColor": PICKED_HEX, "horizonColor": PICKED_HEX,
                    "horizon": 1.0, "softness": 0.01, "strength": 1.0,
                    "density": 1.0, "protection": 0.0
                }
            }}]),
        ),
        json!([]),
    );
    assert_same_picked_colour(solid, pixel(&sky_rgba, W / 2, H / 4), "gpu-sky");

    // 2. gpu-gradient-map (customStops)
    let grad_rgba = render_managed(
        full_shape(
            "#808080",
            json!([{ "id": "fx-grad", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-gradient-map",
                "params": {
                    "preset": "custom",
                    "customStops": format!("{PICKED_HEX},{PICKED_HEX}"),
                    "mix": 1.0
                }
            }}]),
        ),
        json!([]),
    );
    assert_same_picked_colour(solid, pixel(&grad_rgba, W / 2, H / 2), "gpu-gradient-map");

    // 3. gpu-halftone (colorFront & colorBack)
    let halftone_rgba = render_managed(
        full_shape(
            "#000000",
            json!([{ "id": "fx-ht", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-halftone",
                "params": {
                    "colorFront": PICKED_HEX, "colorBack": PICKED_HEX,
                    "grainMixer": 0.0, "grainOverlay": 0.0, "originalColors": false
                }
            }}]),
        ),
        json!([]),
    );
    assert_same_picked_colour(solid, pixel(&halftone_rgba, W / 2, H / 2), "gpu-halftone");

    // 4. gpu-ink (inkColor & paperColor)
    let ink_rgba = render_managed(
        full_shape(
            "#ffffff",
            json!([{ "id": "fx-ink", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-ink",
                "params": { "inkColor": PICKED_HEX, "paperColor": PICKED_HEX }
            }}]),
        ),
        json!([]),
    );
    assert_same_picked_colour(solid, pixel(&ink_rgba, W / 2, H / 2), "gpu-ink");

    // 5. gpu-dither (sepia palette brightest swatch matches a solid of the same swatch colour)
    let sepia_hi: [u8; 3] = [245, 230, 200];
    let sepia_solid_rgba = render_managed(full_shape("#f5e6c8", json!([])), json!([]));
    let sepia_solid = pixel(&sepia_solid_rgba, W / 2, H / 2);
    let dither_rgba = render_managed(
        full_shape(
            "#ffffff",
            json!([{ "id": "fx-dither", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-dither",
                "params": {
                    "palette": "sepia", "style": "threshold", "mode": "image",
                    "cellSize": 4, "pattern": "bayer2"
                }
            }}]),
        ),
        json!([]),
    );
    let _ = sepia_hi;
    assert_same_picked_colour(
        sepia_solid,
        pixel(&dither_rgba, W / 2, H / 2),
        "gpu-dither sepia",
    );

    // 6. gpu-chroma-key: a pure green solid keys out cleanly in ACEScg to reveal the background.
    let bg_only_rgba = render_managed(json!([]), json!([]));
    let bg = pixel(&bg_only_rgba, W / 2, H / 2);
    let key_rgba = render_managed(
        full_shape(
            "#00ff00",
            json!([{ "id": "fx-key", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-chroma-key",
                "params": {
                    "keyColor": "green", "tolerance": 0.12, "softness": 0.02, "spillSuppression": 0.0
                }
            }}]),
        ),
        json!([]),
    );
    assert_same_picked_colour(bg, pixel(&key_rgba, W / 2, H / 2), "gpu-chroma-key");

    // 7. Expression Color Control feeding gpu-sky's skyColor & horizonColor.
    let expr_rgba = render_managed(
        full_shape(
            "#ffffff",
            json!([{ "id": "fx-sky", "enabled": true, "effect": {
                "type": "gpu-effect", "gpuEffectType": "gpu-sky",
                "params": {
                    "skyColor": "#000000", "horizonColor": "#000000",
                    "horizon": 1.0, "softness": 0.01, "strength": 1.0,
                    "density": 1.0, "protection": 0.0
                }
            }}]),
        ),
        json!([{
            "itemId": "card",
            "lanes": [],
            "controls": [{
                "id": "brand-color",
                "name": "Brand",
                "kind": "color",
                "value": [codes(PICKED)[0], codes(PICKED)[1], codes(PICKED)[2], 1.0]
            }],
            "expressions": [
                {
                    "type": "expression",
                    "targetProperty": "effect:gpu-sky:fx-sky:skyColor",
                    "source": "effect(\"Brand\")(\"Color\")",
                    "language": "ae",
                    "enabled": true
                },
                {
                    "type": "expression",
                    "targetProperty": "effect:gpu-sky:fx-sky:horizonColor",
                    "source": "effect(\"Brand\")(\"Color\")",
                    "language": "ae",
                    "enabled": true
                }
            ]
        }]),
    );
    assert_same_picked_colour(
        solid,
        pixel(&expr_rgba, W / 2, H / 4),
        "expression color control -> gpu-sky",
    );
}

#[test]
fn scene_linear_working_space_enforcement_accepts_acescg_and_rejects_acescct() {
    use editor_core::commands::{Command, normalize_command_json};
    use editor_engine::color_kit::{check_settings, describe_config};

    let desc = describe_config(STUDIO_CONFIG).expect("describe studio");
    assert!(
        desc.working_spaces.iter().any(|s| s == "ACEScg"),
        "ACEScg must be offered as a working space"
    );
    assert!(
        !desc.working_spaces.iter().any(|s| s == "ACEScct"),
        "log space ACEScct must not be offered as a working space: {:?}",
        desc.working_spaces
    );

    assert!(check_settings(&aces()).is_ok());

    let mut log_settings = aces();
    log_settings.working_space = "ACEScct".into();
    let err = check_settings(&log_settings).unwrap_err();
    assert!(err.contains("scene-linear"), "{err}");

    let mut api = EngineApi::open(&project(None, json!({}), rectangle()), HashMap::new()).unwrap();
    let cmd: Command = serde_json::from_value(normalize_command_json(json!({
        "op": "setProjectMetadata",
        "colorManagement": settings_json(&log_settings)
    })))
    .unwrap();
    let err = api.apply(cmd, None).unwrap_err();
    assert!(format!("{err:?}").contains("scene-linear"), "{err:?}");
}

#[test]
fn sdr_extended_shaper_and_named_ocio_input_space_preserve_super_whites() {
    use editor_engine::color_kit::Signal;
    use editor_gpu::compositing::Picture;
    use editor_gpu::pool::TexturePool;

    let gpu = Gpu::new(false).expect("GPU");
    let kit = ColorKit::new(&gpu.device, &aces()).unwrap();
    let pool = TexturePool::default();

    let upload_f32 = |rgb: [f32; 3]| -> (wgpu::Texture, Picture) {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cm test f32 src"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let px: [[f32; 4]; 4] = [[rgb[0], rgb[1], rgb[2], 1.0]; 4];
        let bytes: Vec<u8> = px
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2 * 16),
                rows_per_image: Some(2),
            },
            tex.size(),
        );
        let pic = Picture::from_view(tex.create_view(&Default::default()));
        (tex, pic)
    };

    let read_f32 = |pic: &Picture| -> [f32; 3] {
        // Copy rendered texture into a COPY_SRC Rgba32Float target via Compositor or direct blit.
        let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cm test f32 read"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let comp = editor_gpu::compositing::Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            editor_gpu::working::WorkingFormat::Float32,
        );
        let placement = editor_gpu::compositing::LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, 2.0, 2.0],
            viewport: [0.0, 0.0, 2.0, 2.0],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        comp.encode_picture(&gpu.device, &mut enc, &dst, &[(placement, pic)]);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cm test readback"),
            size: 256 * 2,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            dst.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(2),
                },
            },
            dst.size(),
        );
        gpu.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = slice.get_mapped_range().unwrap();
        [
            f32::from_le_bytes(data[0..4].try_into().unwrap()),
            f32::from_le_bytes(data[4..8].try_into().unwrap()),
            f32::from_le_bytes(data[8..12].try_into().unwrap()),
        ]
    };

    // 1. SDR input shaper [-0.1, 1.1] preserves float32 super-whites without clipping at [0, 1].
    let (_t1, white_pic) = upload_f32([1.0, 1.0, 1.0]);
    let (_t2, super_pic) = upload_f32([1.08, 1.08, 1.08]);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let white_ws = kit
        .to_working(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &pool,
            &white_pic,
            (2, 2),
            wgpu::TextureFormat::Rgba32Float,
            Signal::Sdr,
        )
        .unwrap();
    let super_ws = kit
        .to_working(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &pool,
            &super_pic,
            (2, 2),
            wgpu::TextureFormat::Rgba32Float,
            Signal::Sdr,
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let white_out = read_f32(&white_ws);
    let super_out = read_f32(&super_ws);
    for c in 0..3 {
        assert!(
            super_out[c] > white_out[c] + 0.1,
            "channel {c}: SDR super-white {super_out:?} was clipped against white {white_out:?}"
        );
    }

    // 2. Named OCIO camera log space ("D-Log D-Gamut") enters ACEScg directly with highlight
    // headroom above SDR white (1.0).
    assert!(kit.has_space("D-Log D-Gamut"));
    let (_t3, dlog_hi) = upload_f32([0.85, 0.85, 0.85]);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let dlog_ws = kit
        .to_working_from_space(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &pool,
            &dlog_hi,
            (2, 2),
            wgpu::TextureFormat::Rgba32Float,
            "D-Log D-Gamut",
        )
        .unwrap();
    gpu.queue.submit([enc.finish()]);
    let dlog_out = read_f32(&dlog_ws);
    for c in 0..3 {
        assert!(
            dlog_out[c] > 2.0,
            "channel {c}: D-Log highlight 0.85 must enter ACEScg above SDR white, got {dlog_out:?}"
        );
    }
}

#[test]
fn missing_ocio_config_falls_back_to_unmanaged_playback_with_warning() {
    use editor_core::project::Project;
    use editor_engine::playback::{Playback, ProjectSetup};
    use editor_engine::schedule::Request;
    use std::sync::mpsc;
    use std::time::Duration;

    let mut missing = aces();
    missing.config = "/nonexistent/missing-on-this-machine.ocio".into();
    let doc = project(Some(&missing), json!({}), rectangle());
    let parsed = Project::parse(&doc).expect("valid local .ocio path syntax parses");

    let gpu = Gpu::new(false).expect("GPU");
    let slots = (0..3)
        .map(|_| {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("fallback slot"),
                size: wgpu::Extent3d {
                    width: W,
                    height: H,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            (texture, 0, false)
        })
        .collect();
    let presenter = FloatReadback {
        slots,
        queue: gpu.queue.clone(),
    };
    let (tx, rx) = mpsc::channel();
    let playback = Playback::spawn_project(
        gpu,
        ProjectSetup {
            project: parsed,
            files: HashMap::new(),
            pictures: HashMap::new(),
            size: Some((W, H)),
            stage_provider: None,
            disk_cache: None,
        },
        presenter,
        move |d| {
            let _ = tx.send(d);
        },
    )
    .expect("missing .ocio config must not block project open");

    let warning = playback
        .color_warning()
        .expect("missing config must record structured ColorConfigWarning");
    assert_eq!(warning.config, missing.config);
    assert_eq!(warning.working_space, missing.working_space);
    assert!(!warning.reason.is_empty());

    playback.request(Request::Seek(0)).unwrap();
    let delivered = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("fallback unmanaged frame must render");
    assert_eq!(delivered.n, 0);
    assert!(playback.failure().is_none());
    playback.release(delivered.frame.slot, delivered.frame.generation);
}

#[test]
fn custom_ocio_file_edit_invalidates_render_graph_and_cache_salt() {
    use editor_core::project::Project;
    use editor_core::render_plan::compile_render_graph;
    use editor_engine::color_kit::insert_color_config_path;
    use editor_engine::render_graph::TwoTierNodeCache;

    let ocio_path = scratch("custom-cache-salt.ocio");
    let yaml_a = studio().serialize().unwrap();
    std::fs::write(&ocio_path, &yaml_a).unwrap();

    let mut cm = aces();
    cm.config = ocio_path.to_string_lossy().into_owned();
    let mut proj = Project::parse(&project(Some(&cm), json!({}), rectangle())).unwrap();
    proj.color_management = Some(cm.clone());

    let gpu = Gpu::new(false).expect("GPU");
    let kit_a = ColorKit::new(&gpu.device, &cm).unwrap();
    let cache = TwoTierNodeCache::with_vram_budget(16 * 1024 * 1024);
    let mut paths = HashMap::new();
    insert_color_config_path(&proj, &mut paths);
    let fp_a = cache.media_fingerprints_for(&paths);
    let hashes_a: Vec<_> = compile_render_graph(&proj, 0, (W, H), 1, false, &fp_a)
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.hash)
        .collect();

    // Edit the .ocio file in place (even immediately within the same second).
    let yaml_b = format!("# edited comment\n{yaml_a}");
    std::fs::write(&ocio_path, &yaml_b).unwrap();

    let kit_b = ColorKit::new(&gpu.device, &cm).unwrap();
    let fp_b = cache.media_fingerprints_for(&paths);
    let hashes_b: Vec<_> = compile_render_graph(&proj, 0, (W, H), 1, false, &fp_b)
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.hash)
        .collect();

    assert_ne!(
        kit_a.cache_salt(),
        kit_b.cache_salt(),
        "ColorKit::cache_salt must change when custom .ocio bytes change"
    );
    assert_ne!(
        hashes_a, hashes_b,
        "render graph node hashes must change immediately when custom .ocio bytes change"
    );
    let _ = std::fs::remove_file(&ocio_path);
}
