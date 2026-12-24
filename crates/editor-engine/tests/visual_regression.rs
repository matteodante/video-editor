#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! Cross-GPU Metal & DX12 golden-frame visual regression suite covering all 2.1.0 render subsystems.
//!
//! Baselines are stored per GPU backend under `tests/fixtures/golden/<backend>/<scenario>.png`
//! (`dx12/` on Windows Direct3D 12, `metal/` on macOS Metal, `other/` fallback).
//!
//! Environment controls:
//! - `EDITOR_UPDATE_GOLDENS=1`: regenerate baselines for the active backend.
//! - `EDITOR_GOLDEN_DIFF_DIR=<dir>`: directory for highlighted visual diff PNGs on mismatch
//!   (defaults to `<temp_dir>/editor-visual-regression-diffs`).

mod support;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use editor_core::compose::{Scene, text_style_at};
use editor_core::effects::{Effect, Param, Pass, passes};
use editor_core::particles::{EmitterShape, ParticleSystemSpec};
use editor_core::pin::mesh as pin_mesh;
use editor_core::project::{
    Camera3D, CameraNodeMode, ColorManagement, MaskShapeKind, Project, SCHEMA_VERSION,
};
use editor_core::puppet::{
    LiquifyBrush, LiquifySpec, LiquifyStroke, PuppetArapSolver, PuppetMeshConfig, PuppetPin,
    triangulate_rgba_silhouette,
};
use editor_core::scene3d_camera::evaluate_camera_3d;
use editor_core::shape::{ShapeStyle, shape_paint_stack};
use editor_core::shape_ops::{
    MergePathsMode, MergePathsModifier, RepeaterComposite, RepeaterModifier, ShapeModifier,
};
use editor_core::text::HAlign;
use editor_core::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextSelector, WigglySelector,
};
use editor_core::track::{
    PlanarTrackConfig, TrackDirection, corner_pin_from_quad, homography_from_quads,
};
use editor_core::transforms::ResolvedTransform;
use editor_engine::api::EngineApi;
use editor_engine::color_kit::{ColorKit, OutputTarget};
use editor_engine::gltf_loader::{build_procedural_glb, procedural_cube, procedural_uv_sphere};
use editor_engine::render_graph::{
    ParticleLayerInput, ParticlePass, Scene3dAssetCache, Scene3dViewOptions, WarpOp, WarpPass,
    execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_engine::tracker::{GrayFrame, track_planar_sequence, warp_frame_homography};
use editor_gpu::compositing::pin::PinWarper;
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::effect_chain::{ChainDataTexture, ChainPass, DataBinding, EffectChain};
use editor_gpu::effects::liquify::LiquifyFilterMode;
use editor_gpu::effects::puppet::PuppetRenderOptions;
use editor_gpu::scene3d::{Scene3dQuad, Scene3dRenderer};
use editor_gpu::text::TextPainter;
use editor_gpu::working::{self, WorkingFormat};
use editor_types::text::{StrokeCap, StrokeJoin, TextDraw, TextPaint, TextShape};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use support::{ARABIC, CJK, EMOJI, INTER, INTER_BOLD, closed_book, font, paint_with, style};

const W: u32 = 320;
const H: u32 = 180;

const MAX_CHANNEL_DELTA: u8 = 2;
const MAX_MEAN_ABS_ERROR: f64 = 0.25;
const MIN_SSIM: f64 = 0.999;

struct SharedGpu {
    gpu: Gpu,
    errors: Arc<AtomicUsize>,
}

static SHARED_GPU: OnceLock<SharedGpu> = OnceLock::new();

fn shared_gpu() -> &'static SharedGpu {
    SHARED_GPU.get_or_init(|| {
        let gpu = Gpu::new(true).expect("GPU adapter");
        let errors = Arc::new(AtomicUsize::new(0));
        let err_clone = Arc::clone(&errors);
        gpu.device.on_uncaptured_error(Arc::new(move |err| {
            eprintln!("wgpu uncaptured error: {err}");
            err_clone.fetch_add(1, Ordering::Relaxed);
        }));
        SharedGpu { gpu, errors }
    })
}

fn backend_name(gpu: &Gpu) -> &'static str {
    match gpu.adapter.get_info().backend {
        wgpu::Backend::Dx12 => "dx12",
        wgpu::Backend::Metal => "metal",
        _ => "other",
    }
}

fn golden_dir(backend: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/golden")
        .join(backend)
}

fn golden_path(backend: &str, scenario: &str) -> PathBuf {
    golden_dir(backend).join(format!("{scenario}.png"))
}

fn diff_output_dir() -> PathBuf {
    if let Ok(raw) = std::env::var("EDITOR_GOLDEN_DIFF_DIR")
        && !raw.trim().is_empty()
    {
        return PathBuf::from(raw);
    }
    std::env::temp_dir().join("editor-visual-regression-diffs")
}

fn update_goldens_enabled() -> bool {
    std::env::var("EDITOR_UPDATE_GOLDENS").as_deref() == Ok("1")
}

#[derive(Clone, Copy, Debug)]
struct ComparisonMetrics {
    ssim: f64,
    mean_abs_error: f64,
    max_channel_delta: u8,
}

#[derive(Clone, Debug)]
struct ComparisonFailure {
    metrics: ComparisonMetrics,
    diff_path: PathBuf,
    message: String,
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create png directory");
    }
    let file = File::create(path).expect("create png");
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("write png header");
    writer.write_image_data(rgba).expect("write png data");
}

fn load_rgba_png(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("read png info {}: {e}", path.display()))?;
    let buf_len = reader
        .output_buffer_size()
        .ok_or_else(|| format!("png output buffer size overflow for {}", path.display()))?;
    let mut buf = vec![0u8; buf_len];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("decode png frame {}: {e}", path.display()))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(format!(
            "expected 8-bit RGBA PNG at {}, got {:?} {:?}",
            path.display(),
            info.color_type,
            info.bit_depth
        ));
    }
    buf.truncate(info.buffer_size());
    Ok((info.width, info.height, buf))
}

fn luma(px: &[u8]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

/// Computes block-wise 8x8 luma SSIM (covering the full image including clamped edge blocks),
/// mean absolute RGBA channel error (0..255), and max single-channel delta (0..255).
fn compute_metrics(width: u32, height: u32, actual: &[u8], expected: &[u8]) -> ComparisonMetrics {
    assert_eq!(actual.len(), expected.len());
    let mut abs_sum = 0u64;
    let mut max_channel_delta = 0u8;
    for (&a, &b) in actual.iter().zip(expected.iter()) {
        let d = a.abs_diff(b);
        abs_sum += u64::from(d);
        if d > max_channel_delta {
            max_channel_delta = d;
        }
    }
    let mean_abs_error = abs_sum as f64 / actual.len().max(1) as f64;

    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);

    let w = width as usize;
    let h = height as usize;
    let mut xs: Vec<usize> = (0..w.saturating_sub(7)).step_by(8).collect();
    if w >= 8 && xs.last().copied().unwrap_or(0) != w - 8 {
        xs.push(w - 8);
    }
    let mut ys: Vec<usize> = (0..h.saturating_sub(7)).step_by(8).collect();
    if h >= 8 && ys.last().copied().unwrap_or(0) != h - 8 {
        ys.push(h - 8);
    }

    let mut ssim_sum = 0.0;
    let block_count = (xs.len() * ys.len()).max(1) as f64;
    for &by in &ys {
        for &bx in &xs {
            let mut sum_a = 0.0;
            let mut sum_b = 0.0;
            let mut sum_aa = 0.0;
            let mut sum_bb = 0.0;
            let mut sum_ab = 0.0;
            for dy in 0..8 {
                for dx in 0..8 {
                    let off = ((by + dy) * w + (bx + dx)) * 4;
                    let la = luma(&actual[off..off + 4]);
                    let lb = luma(&expected[off..off + 4]);
                    sum_a += la;
                    sum_b += lb;
                    sum_aa += la * la;
                    sum_bb += lb * lb;
                    sum_ab += la * lb;
                }
            }
            let n = 64.0;
            let mu_a = sum_a / n;
            let mu_b = sum_b / n;
            let var_a = (sum_aa / n - mu_a * mu_a).max(0.0);
            let var_b = (sum_bb / n - mu_b * mu_b).max(0.0);
            let cov = sum_ab / n - mu_a * mu_b;
            let num = (2.0 * mu_a * mu_b + C1) * (2.0 * cov + C2);
            let den = (mu_a * mu_a + mu_b * mu_b + C1) * (var_a + var_b + C2);
            ssim_sum += num / den.max(1e-9);
        }
    }

    ComparisonMetrics {
        ssim: ssim_sum / block_count,
        mean_abs_error,
        max_channel_delta,
    }
}

/// Writes a 3-panel highlighted diff PNG (`[expected | actual | magnified red-channel diff overlay]`).
fn write_highlighted_diff_png(
    path: &Path,
    width: u32,
    height: u32,
    expected: &[u8],
    actual: &[u8],
) {
    let w = width as usize;
    let h = height as usize;
    let out_w = w * 3;
    let mut out = vec![0u8; out_w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let src_off = (y * w + x) * 4;
            let exp_px = &expected[src_off..src_off + 4];
            let act_px = &actual[src_off..src_off + 4];

            // Panel 0: expected baseline.
            let dst0 = (y * out_w + x) * 4;
            out[dst0..dst0 + 4].copy_from_slice(exp_px);

            // Panel 1: actual render.
            let dst1 = (y * out_w + w + x) * 4;
            out[dst1..dst1 + 4].copy_from_slice(act_px);

            // Panel 2: dimmed actual with bright magnified red-channel diff highlight.
            let dr = act_px[0].abs_diff(exp_px[0]);
            let dg = act_px[1].abs_diff(exp_px[1]);
            let db = act_px[2].abs_diff(exp_px[2]);
            let da = act_px[3].abs_diff(exp_px[3]);
            let peak = dr.max(dg).max(db).max(da);
            let base_luma = (luma(act_px) * 0.35).round().clamp(0.0, 255.0) as u8;
            let dst2 = (y * out_w + 2 * w + x) * 4;
            if peak > 0 {
                let red = 110u8.saturating_add(peak.saturating_mul(8));
                out[dst2] = red;
                out[dst2 + 1] = base_luma / 4;
                out[dst2 + 2] = base_luma / 4;
                out[dst2 + 3] = 255;
            } else {
                out[dst2] = base_luma;
                out[dst2 + 1] = base_luma;
                out[dst2 + 2] = base_luma;
                out[dst2 + 3] = 255;
            }
        }
    }
    save_rgba_png(path, width * 3, height, &out);
}

fn assert_non_uniform_image(scenario: &str, rgba: &[u8]) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for px in rgba.as_chunks::<4>().0 {
        let y = luma(px);
        lo = lo.min(y);
        hi = hi.max(y);
    }
    assert!(
        hi - lo >= 20.0,
        "scenario `{scenario}` rendered nearly uniform (luma range {lo:.1}..{hi:.1})"
    );
}

fn compare_frame_against_baseline(
    scenario: &str,
    backend: &str,
    baseline_path: &Path,
    diff_dir: &Path,
    w: u32,
    h: u32,
    actual: &[u8],
) -> Result<ComparisonMetrics, ComparisonFailure> {
    if !baseline_path.is_file() {
        panic!(
            "missing golden baseline {}; run EDITOR_UPDATE_GOLDENS=1 cargo test -p editor-engine --test visual_regression",
            baseline_path.display()
        );
    }
    let (ew, eh, expected) = load_rgba_png(baseline_path).expect("load golden baseline PNG");
    assert_eq!(
        (ew, eh),
        (w, h),
        "golden `{scenario}` dimension mismatch: baseline {ew}x{eh} vs rendered {w}x{h}"
    );
    let metrics = compute_metrics(w, h, actual, &expected);
    if metrics.max_channel_delta > MAX_CHANNEL_DELTA
        || metrics.mean_abs_error > MAX_MEAN_ABS_ERROR
        || metrics.ssim < MIN_SSIM
    {
        let diff_path = diff_dir.join(format!("{backend}-{scenario}-diff.png"));
        write_highlighted_diff_png(&diff_path, w, h, &expected, actual);
        let message = format!(
            "visual regression `{scenario}` ({backend}) failed: ssim={:.6} (min {:.3}), mean_abs_error={:.4} (max {:.2}), max_channel_delta={} (max {}). Highlighted diff PNG: {}",
            metrics.ssim,
            MIN_SSIM,
            metrics.mean_abs_error,
            MAX_MEAN_ABS_ERROR,
            metrics.max_channel_delta,
            MAX_CHANNEL_DELTA,
            diff_path.display()
        );
        return Err(ComparisonFailure {
            metrics,
            diff_path,
            message,
        });
    }
    Ok(metrics)
}

fn emit_result_line(
    scenario: &str,
    backend: &str,
    status: &str,
    metrics: ComparisonMetrics,
    elapsed_ms: f64,
    baseline: &Path,
    diff: Option<&Path>,
) {
    let record = json!({
        "scenario": scenario,
        "backend": backend,
        "status": status,
        "ssim": (metrics.ssim * 1_000_000.0).round() / 1_000_000.0,
        "mean_abs_error": (metrics.mean_abs_error * 10_000.0).round() / 10_000.0,
        "max_channel_delta": metrics.max_channel_delta,
        "ms": (elapsed_ms * 100.0).round() / 100.0,
        "baseline": baseline.to_string_lossy(),
        "diff": diff.map(|p| p.to_string_lossy().into_owned()),
    });
    println!("\nGOLDEN_RESULT {record}");
}

fn assert_visual_scenario(scenario: &str, render_fn: impl FnOnce(&Gpu) -> Vec<u8>) {
    let shared = shared_gpu();
    let gpu = &shared.gpu;
    let errors_before = shared.errors.load(Ordering::Relaxed);
    let backend = backend_name(gpu);
    let baseline = golden_path(backend, scenario);

    let t0 = Instant::now();
    let actual = render_fn(gpu);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let errors_after = shared.errors.load(Ordering::Relaxed);
    assert_eq!(
        errors_after, errors_before,
        "scenario `{scenario}` produced uncaptured wgpu validation errors"
    );
    assert_eq!(
        actual.len(),
        (W * H * 4) as usize,
        "scenario `{scenario}` returned wrong RGBA byte length"
    );
    assert_non_uniform_image(scenario, &actual);

    if update_goldens_enabled() {
        save_rgba_png(&baseline, W, H, &actual);
        emit_result_line(
            scenario,
            backend,
            "UPDATED",
            ComparisonMetrics {
                ssim: 1.0,
                mean_abs_error: 0.0,
                max_channel_delta: 0,
            },
            elapsed_ms,
            &baseline,
            None,
        );
        return;
    }

    let diff_dir = diff_output_dir();
    match compare_frame_against_baseline(scenario, backend, &baseline, &diff_dir, W, H, &actual) {
        Ok(metrics) => {
            emit_result_line(
                scenario, backend, "PASS", metrics, elapsed_ms, &baseline, None,
            );
        }
        Err(failure) => {
            emit_result_line(
                scenario,
                backend,
                "FAIL",
                failure.metrics,
                elapsed_ms,
                &baseline,
                Some(&failure.diff_path),
            );
            panic!("{}", failure.message);
        }
    }
}

// ---- GPU readback & procedural asset helpers ----

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = -14i32;
            let mut m = frac;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            (sign << 31) | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        (sign << 31) | (0xff << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

fn readback_texture_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let w = texture.width();
    let h = texture.height();
    let bpp = match texture.format() {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => 4u32,
        wgpu::TextureFormat::Rgba16Float => 8u32,
        wgpu::TextureFormat::Rgba32Float => 16u32,
        other => panic!("unsupported texture readback format {other:?}"),
    };
    let row_bytes = (w * bpp) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("visual_regression readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let dst = (y * w as usize + x) * 4;
            match bpp {
                4 => {
                    let src = y * padded + x * 4;
                    rgba[dst..dst + 4].copy_from_slice(&mapped[src..src + 4]);
                }
                8 => {
                    let src = y * padded + x * 8;
                    for c in 0..4 {
                        let bits =
                            u16::from_le_bytes([mapped[src + c * 2], mapped[src + c * 2 + 1]]);
                        let f = f16_to_f32(bits);
                        assert!(f.is_finite(), "non-finite f16 channel at ({x}, {y})");
                        rgba[dst + c] = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                16 => {
                    let src = y * padded + x * 16;
                    for c in 0..4 {
                        let f = f32::from_le_bytes(
                            mapped[src + c * 4..src + c * 4 + 4].try_into().unwrap(),
                        );
                        assert!(f.is_finite(), "non-finite f32 channel at ({x}, {y})");
                        rgba[dst + c] = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    rgba
}

fn readback_picture_rgba8(
    gpu: &Gpu,
    compositor: &Compositor,
    pic: &Picture,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    background: [u8; 3],
) -> Vec<u8> {
    let (w, h) = size;
    let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("visual_regression composite target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w as f32, h as f32],
        viewport: [0.0, 0.0, w as f32, h as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    compositor.encode_layers(
        &gpu.device,
        &mut enc,
        &out_tex,
        background,
        &[(placement, pic, None)],
    );
    gpu.queue.submit([enc.finish()]);
    readback_texture_rgba8(gpu, &out_tex)
}

fn upload_rgba32f(gpu: &Gpu, w: u32, h: u32, pixels: &[[f32; 4]]) -> (wgpu::Texture, Picture) {
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("visual_regression rgba32f src"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let raw: Vec<u8> = pixels
        .iter()
        .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
        .collect();
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
}

fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

fn track(id: &str, order: u32, visible: bool) -> Value {
    json!({
        "id": id,
        "name": id,
        "kind": "video",
        "order": order,
        "visible": visible,
        "muted": false,
        "solo": false,
        "volume": 0,
        "items": []
    })
}

fn temp_asset_path(tag: &str, ext: &str) -> PathBuf {
    std::env::temp_dir().join(format!("editor_visreg_{tag}_{}.{ext}", std::process::id()))
}

fn render_project_frame(
    gpu: &Gpu,
    project_json: &str,
    media: HashMap<String, PathBuf>,
    frame: i64,
) -> Vec<u8> {
    let api = EngineApi::open(project_json, media).expect("open synthetic project");
    let (w, h, rgba) = api
        .render_frame_rgba(gpu, frame, false)
        .expect("render frame via EngineApi");
    assert_eq!((w, h), (W, H));
    rgba
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h6 as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

// ---- Scenario 1: Boolean Masks + Positive/Negative Expansion ----

#[test]
fn visual_01_boolean_masks_and_expansion() {
    assert_visual_scenario("boolean_masks_and_expansion", |gpu| {
        let plate_path = temp_asset_path("bool_mask_plate", "png");
        let mut plate = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let u = x as f32 / W as f32;
                let v = y as f32 / H as f32;
                let stripe = (((x + y) / 10) % 2) as f32;
                let r = ((0.88 - 0.35 * u + 0.12 * stripe).clamp(0.0, 1.0) * 255.0) as u8;
                let g = ((0.28 + 0.52 * v + 0.08 * stripe).clamp(0.0, 1.0) * 255.0) as u8;
                let b = ((0.35 + 0.55 * u).clamp(0.0, 1.0) * 255.0) as u8;
                plate.extend_from_slice(&[r, g, b, 255]);
            }
        }
        save_rgba_png(&plate_path, W, H, &plate);

        let project = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "visreg-boolean-masks",
            "name": "Boolean Masks and Expansion",
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#141c2c" },
            "timeline": {
                "tracks": [
                    track("m0", 0, true),
                    track("m1", 1, true),
                    track("m2", 2, true),
                    track("fg", 3, true),
                    track("bg", 4, true)
                ],
                "items": [
                    {
                        "id": "m0", "type": "shape", "trackId": "m0", "from": 0, "durationInFrames": 30,
                        "shapeType": "ellipse", "fillColor": "#ffffff",
                        "isMask": true, "maskType": "alpha", "maskMode": "add",
                        "maskExpansion": 10.0, "maskFeather": 0.0,
                        "transform": { "x": -10, "y": 0, "width": 210, "height": 124, "rotation": -6, "opacity": 1.0 }
                    },
                    {
                        "id": "m1", "type": "shape", "trackId": "m1", "from": 0, "durationInFrames": 30,
                        "shapeType": "star", "points": 5, "innerRadius": 0.45, "fillColor": "#ffffff",
                        "isMask": true, "maskType": "alpha", "maskMode": "subtract",
                        "maskExpansion": -6.0, "maskFeather": 0.0,
                        "transform": { "x": -14, "y": 4, "width": 110, "height": 110, "rotation": 12, "opacity": 1.0 }
                    },
                    {
                        "id": "m2", "type": "shape", "trackId": "m2", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#ffffff",
                        "isMask": true, "maskType": "alpha", "maskMode": "intersect",
                        "maskExpansion": 8.0, "maskFeather": 0.0,
                        "transform": { "x": 12, "y": 0, "width": 230, "height": 112, "rotation": 14, "opacity": 1.0 }
                    },
                    {
                        "id": "fg_plate", "type": "image", "mediaId": "plate", "trackId": "fg",
                        "from": 0, "durationInFrames": 30,
                        "transform": { "x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1.0 }
                    },
                    {
                        "id": "bg_accent", "type": "shape", "trackId": "bg", "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#283c54",
                        "transform": { "x": 0, "y": 0, "width": 260, "height": 42, "rotation": -22, "opacity": 1.0 }
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        })
        .to_string();

        let media = HashMap::from([("plate".to_owned(), plate_path.clone())]);
        let rgba = render_project_frame(gpu, &project, media, 5);
        let _ = std::fs::remove_file(&plate_path);
        rgba
    });
}

// ---- Scenario 2: Layer Styles Combo ----

#[test]
fn visual_02_layer_styles_combo() {
    assert_visual_scenario("layer_styles_combo", |gpu| {
        let project = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "visreg-layer-styles",
            "name": "Layer Styles Combo",
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#4c5462" },
            "timeline": {
                "tracks": [
                    track("overlay", 0, true),
                    track("hero", 1, true),
                    track("badges", 2, true)
                ],
                "items": [
                    {
                        "id": "badge_left", "type": "shape", "trackId": "badges",
                        "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "cornerRadius": 12, "fillColor": "#2b6cb0",
                        "transform": { "x": -96, "y": 0, "width": 78, "height": 96, "rotation": -4, "opacity": 1.0 },
                        "layerStyles": [
                            { "id": "ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.85, "angle": 125, "distance": 8, "spread": 10, "size": 6 },
                            { "id": "og", "kind": "outerGlow", "color": "#ffd84d", "opacity": 0.9, "spread": 20, "size": 9 },
                            { "id": "st", "kind": "stroke", "color": "#ff3850", "opacity": 1.0, "size": 3, "position": "outside" }
                        ]
                    },
                    {
                        "id": "badge_right", "type": "shape", "trackId": "badges",
                        "from": 0, "durationInFrames": 30,
                        "shapeType": "circle", "fillColor": "#2c8c78",
                        "transform": { "x": 96, "y": 0, "width": 84, "height": 84, "rotation": 0, "opacity": 1.0 },
                        "layerStyles": [
                            { "id": "is", "kind": "innerShadow", "color": "#000000", "opacity": 0.8, "angle": 120, "distance": 6, "choke": 0, "size": 5 },
                            { "id": "ig", "kind": "innerGlow", "color": "#a8ff78", "opacity": 0.95, "choke": 15, "size": 9 },
                            { "id": "bv", "kind": "bevel", "color": "#ffffff", "secondaryColor": "#0a1020", "opacity": 1.0, "angle": 125, "altitude": 30, "depth": 220, "size": 7, "soften": 0 }
                        ]
                    },
                    {
                        "id": "hero_card", "type": "shape", "trackId": "hero",
                        "from": 0, "durationInFrames": 30,
                        "shapeType": "star", "points": 6, "innerRadius": 0.58, "fillColor": "#4060c8",
                        "transform": { "x": 0, "y": 0, "width": 98, "height": 98, "rotation": 8, "opacity": 1.0 },
                        "layerStyles": [
                            { "id": "h_ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.85, "angle": 135, "distance": 7, "spread": 5, "size": 5 },
                            { "id": "h_og", "kind": "outerGlow", "color": "#5ce1e6", "opacity": 0.8, "spread": 15, "size": 8 },
                            { "id": "h_ig", "kind": "innerGlow", "color": "#fff080", "opacity": 0.85, "choke": 10, "size": 6 },
                            { "id": "h_bv", "kind": "bevel", "color": "#ffffff", "secondaryColor": "#000000", "opacity": 0.95, "angle": 120, "altitude": 35, "depth": 180, "size": 5, "soften": 0 },
                            { "id": "h_st", "kind": "stroke", "color": "#ffffff", "opacity": 1.0, "size": 2, "position": "outside" }
                        ]
                    },
                    {
                        "id": "color_overlay_tint", "type": "shape", "trackId": "overlay",
                        "from": 0, "durationInFrames": 30,
                        "shapeType": "rectangle", "fillColor": "#ff6a2b",
                        "blendMode": "color",
                        "transform": { "x": 0, "y": 0, "width": 64, "height": 110, "rotation": 0, "opacity": 0.65 }
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        })
        .to_string();

        render_project_frame(gpu, &project, HashMap::new(), 5)
    });
}

// ---- Scenario 3: Alpha and Luma Track Matte ----

#[test]
fn visual_03_track_matte_alpha_and_luma() {
    assert_visual_scenario("track_matte_alpha_and_luma", |gpu| {
        let luma_path = temp_asset_path("luma_matte_ramp", "png");
        let mut luma_px = Vec::with_capacity((128 * 128 * 4) as usize);
        for y in 0..128u32 {
            for x in 0..128u32 {
                let dx = (x as f32 - 63.5) / 60.0;
                let dy = (y as f32 - 63.5) / 60.0;
                let radial = (1.0 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                let ramp = (x as f32 / 127.0) * 0.65 + radial * 0.35;
                let v = (ramp.clamp(0.0, 1.0) * 255.0).round() as u8;
                luma_px.extend_from_slice(&[v, v, v, 255]);
            }
        }
        save_rgba_png(&luma_path, 128, 128, &luma_px);

        let pattern_path = temp_asset_path("track_matte_fill", "png");
        let mut pat = Vec::with_capacity((160 * 160 * 4) as usize);
        for y in 0..160u32 {
            for x in 0..160u32 {
                let band = ((x / 12 + y / 12) % 2) as u8;
                let px = if band == 0 {
                    [245, 110, 50, 255]
                } else {
                    [50, 195, 240, 255]
                };
                pat.extend_from_slice(&px);
            }
        }
        save_rgba_png(&pattern_path, 160, 160, &pat);

        let project = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "visreg-track-matte",
            "name": "Track Matte Alpha and Luma",
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#121822" },
            "timeline": {
                "tracks": [
                    track("t_alpha_matte", 0, true),
                    track("t_alpha_fill", 1, true),
                    track("t_luma_matte", 2, true),
                    track("t_luma_fill", 3, true)
                ],
                "items": [
                    {
                        "id": "alpha_matte", "type": "shape", "trackId": "t_alpha_matte",
                        "from": 0, "durationInFrames": 30,
                        "shapeType": "star", "points": 5, "innerRadius": 0.45, "fillColor": "#ffffff",
                        "transform": { "x": -78, "y": 0, "width": 124, "height": 124, "rotation": -10, "opacity": 1.0 }
                    },
                    {
                        "id": "alpha_fill", "type": "image", "mediaId": "pattern", "trackId": "t_alpha_fill",
                        "from": 0, "durationInFrames": 30,
                        "trackMatte": { "layerId": "alpha_matte", "mode": "alpha" },
                        "transform": { "x": -78, "y": 0, "width": 144, "height": 144, "rotation": 0, "opacity": 1.0 }
                    },
                    {
                        "id": "luma_matte", "type": "image", "mediaId": "luma_ramp", "trackId": "t_luma_matte",
                        "from": 0, "durationInFrames": 30,
                        "transform": { "x": 78, "y": 0, "width": 128, "height": 128, "rotation": 0, "opacity": 1.0 }
                    },
                    {
                        "id": "luma_fill", "type": "image", "mediaId": "pattern", "trackId": "t_luma_fill",
                        "from": 0, "durationInFrames": 30,
                        "trackMatte": { "layerId": "luma_matte", "mode": "luma" },
                        "transform": { "x": 78, "y": 0, "width": 144, "height": 144, "rotation": 15, "opacity": 1.0 }
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        })
        .to_string();

        let media = HashMap::from([
            ("luma_ramp".to_owned(), luma_path.clone()),
            ("pattern".to_owned(), pattern_path.clone()),
        ]);
        let rgba = render_project_frame(gpu, &project, media, 5);
        let _ = std::fs::remove_file(&luma_path);
        let _ = std::fs::remove_file(&pattern_path);
        rgba
    });
}

// ---- Scenario 4: Nested Precomp Time Remapping ----

#[test]
fn visual_04_precomp_time_remap() {
    assert_visual_scenario("precomp_time_remap", |gpu| {
        let subcomp = json!({
            "id": "clock_comp",
            "name": "Clock Comp",
            "fps": 30,
            "width": W,
            "height": H,
            "durationInFrames": 30,
            "transitions": [],
            "tracks": [track("st2", 0, true), track("st1", 1, true), track("st0", 2, true)],
            "items": [
                {
                    "id": "plate", "type": "shape", "trackId": "st0", "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "cornerRadius": 10, "fillColor": "#1c3352",
                    "transform": { "x": 0, "y": 0, "width": 280, "height": 130, "rotation": 0, "opacity": 1.0 }
                },
                {
                    "id": "sweeper", "type": "shape", "trackId": "st1", "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#f4b942",
                    "transform": { "x": 0, "y": 0, "width": 18, "height": 104, "rotation": 0, "opacity": 1.0 }
                },
                {
                    "id": "spinner", "type": "shape", "trackId": "st2", "from": 0, "durationInFrames": 30,
                    "shapeType": "star", "points": 5, "innerRadius": 0.45, "fillColor": "#e85d75",
                    "transform": { "x": 0, "y": 0, "width": 54, "height": 54, "rotation": 0, "opacity": 1.0 }
                }
            ],
            "keyframes": [
                {
                    "itemId": "sweeper",
                    "lanes": [{
                        "property": "x",
                        "keyframes": [
                            { "id": "sx0", "frame": 0, "value": -115, "easing": "linear" },
                            { "id": "sx1", "frame": 29, "value": 115, "easing": "linear" }
                        ]
                    }]
                },
                {
                    "itemId": "spinner",
                    "lanes": [
                        {
                            "property": "x",
                            "keyframes": [
                                { "id": "px0", "frame": 0, "value": 105, "easing": "linear" },
                                { "id": "px1", "frame": 29, "value": -105, "easing": "linear" }
                            ]
                        },
                        {
                            "property": "rotation",
                            "keyframes": [
                                { "id": "pr0", "frame": 0, "value": 0, "easing": "linear" },
                                { "id": "pr1", "frame": 29, "value": 180, "easing": "linear" }
                            ]
                        }
                    ]
                }
            ]
        });

        let project = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "visreg-precomp-remap",
            "name": "Precomp Time Remap",
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#0c1018" },
            "timeline": {
                "tracks": [track("t_top", 0, true), track("t_bot", 1, true)],
                "items": [
                    {
                        "id": "nest_rev", "type": "composition", "trackId": "t_top",
                        "compositionId": "clock_comp", "from": 0, "durationInFrames": 90,
                        "compositionWidth": W, "compositionHeight": H, "sourceStart": 0, "speed": 1,
                        "transform": { "x": 0, "y": -42, "width": 296, "height": 82, "rotation": 0, "opacity": 1.0 }
                    },
                    {
                        "id": "nest_hold", "type": "composition", "trackId": "t_bot",
                        "compositionId": "clock_comp", "from": 0, "durationInFrames": 90,
                        "compositionWidth": W, "compositionHeight": H, "sourceStart": 0, "speed": 1,
                        "transform": { "x": 0, "y": 44, "width": 296, "height": 82, "rotation": 0, "opacity": 1.0 }
                    }
                ],
                "transitions": [],
                "keyframes": [
                    {
                        "itemId": "nest_rev",
                        "lanes": [{
                            "property": "timeRemap",
                            "keyframes": [
                                { "id": "r0", "frame": 0, "value": 0.9, "easing": "linear" },
                                { "id": "r1", "frame": 60, "value": 0.1, "easing": "linear" }
                            ]
                        }]
                    },
                    {
                        "itemId": "nest_hold",
                        "lanes": [{
                            "property": "timeRemap",
                            "keyframes": [
                                { "id": "h0", "frame": 0, "value": 0.2, "easing": "linear" },
                                { "id": "h1", "frame": 20, "value": 0.75, "easing": "linear" },
                                { "id": "h2", "frame": 60, "value": 0.75, "easing": "linear" }
                            ]
                        }]
                    }
                ],
                "compositions": [subcomp]
            }
        })
        .to_string();

        // Outer frame 42: top comp is remapped backwards (~0.34 s -> frame ~10),
        // bottom comp is frozen on the 0.75 s hold (~frame 22.5).
        render_project_frame(gpu, &project, HashMap::new(), 42)
    });
}

// ---- Scenario 5: Float32 HDR Highlights Tone-Mapped via ACES ColorKit ----

#[test]
fn visual_05_fp32_hdr_tonemap() {
    assert_visual_scenario("fp32_hdr_tonemap", |gpu| {
        assert!(
            working::supported(&gpu.device, WorkingFormat::Float32),
            "adapter must support FLOAT32_FILTERABLE for fp32_hdr_tonemap"
        );

        let mut hdr_pixels = Vec::with_capacity((W * H) as usize);
        for y in 0..H {
            for x in 0..W {
                let u = x as f32 / (W - 1) as f32;
                let v = y as f32 / (H - 1) as f32;
                // Exponential scene-linear luminance ramp spanning 0.01 .. 14.0 (> 1.0 HDR highlights).
                let exposure = 0.015 * 2.0f32.powf(u * 9.8);
                let rgb = if y < H / 3 {
                    // Warm golden specular highlight strip reaching > 10.0 in red/green.
                    [exposure * 1.4, exposure * 0.72, exposure * 0.22]
                } else if y < (2 * H) / 3 {
                    // Neutral HDR step ramp with bright sun disc in center.
                    let dx = (x as f32 - W as f32 * 0.65) / 28.0;
                    let dy = (y as f32 - H as f32 * 0.5) / 28.0;
                    let sun = (-1.6 * (dx * dx + dy * dy)).exp() * 12.0;
                    [exposure + sun, exposure + sun * 0.85, exposure + sun * 0.5]
                } else {
                    // Cool cyan/magenta HDR neon band.
                    let wave = 0.5 + 0.5 * (v * 18.0 + u * 9.0).sin();
                    [
                        exposure * (0.25 + 0.9 * wave),
                        exposure * (0.85 - 0.3 * wave),
                        exposure * 1.35,
                    ]
                };
                hdr_pixels.push([rgb[0], rgb[1], rgb[2], 1.0]);
            }
        }

        let (_src_tex, src_pic) = upload_rgba32f(gpu, W, H, &hdr_pixels);
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("fp32 EffectChain");

        // Run a Float32 GPU exposure + saturation pass so HDR values > 1.0 stay unclamped in fp32.
        let mut exp_params = BTreeMap::new();
        exp_params.insert("exposure".into(), Param::Number(0.35));
        let mut sat_params = BTreeMap::new();
        sat_params.insert("amount".into(), Param::Number(1.12));
        let planned = passes(
            &[
                Effect {
                    id: "exp".into(),
                    kind: "gpu-exposure".into(),
                    enabled: true,
                    params: exp_params,
                },
                Effect {
                    id: "sat".into(),
                    kind: "gpu-saturation".into(),
                    enabled: true,
                    params: sat_params,
                },
            ],
            f64::from(W),
            f64::from(H),
            0.0,
        )
        .expect("plan fp32 effects");

        let chain_passes: Vec<ChainPass<'_>> = planned
            .iter()
            .map(|p| match p {
                Pass::Single { kind, uniforms } => ChainPass::Single { kind, uniforms },
                Pass::Batch { uniforms } => ChainPass::Batch { uniforms },
                _ => panic!("unexpected pass variant for fp32 exposure/saturation"),
            })
            .collect();

        let color = ColorManagement::aces();
        let kit = ColorKit::new(&gpu.device, &color).expect("ACES ColorKit");
        let dst = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visreg fp32 tonemapped"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let graded = chain
            .paint(&gpu.device, &mut enc, &src_pic, (W, H), &chain_passes)
            .expect("paint fp32 effects");
        let graded_view = graded
            .texture()
            .expect("fp32 graded texture")
            .create_view(&Default::default());
        kit.to_target(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &graded_view,
            &dst,
            OutputTarget::Sdr,
        )
        .expect("ACES SDR tone-map");
        gpu.queue.submit([enc.finish()]);
        readback_texture_rgba8(gpu, &dst)
    });
}

// ---- Scenario 6: 5-Curve Hue Curves Secondary Grade ----

#[test]
fn visual_06_hue_curves_secondary_grade() {
    assert_visual_scenario("hue_curves_secondary_grade", |gpu| {
        let mut src_pixels = Vec::with_capacity((W * H) as usize);
        for y in 0..H {
            for x in 0..W {
                let u = x as f32 / (W - 1) as f32;
                let v = y as f32 / (H - 1) as f32;
                let rgb = if y < (H * 2) / 3 {
                    // Full HSV spectrum across X, saturation & value modulation across Y.
                    let vy = y as f32 / ((H * 2) / 3 - 1) as f32;
                    let sat = (0.15 + 0.85 * (1.0 - (vy - 0.5).abs() * 1.4)).clamp(0.0, 1.0);
                    let val = (0.25 + 0.72 * vy).clamp(0.0, 1.0);
                    hsv_to_rgb(u, sat, val)
                } else {
                    // Bottom strip: luminance vs saturation stepped chart.
                    let band = ((x * 6) / W) as f32 / 6.0;
                    let luma_ramp = (y - (H * 2) / 3) as f32 / (H / 3) as f32;
                    hsv_to_rgb(band + 0.06, 0.2 + 0.75 * v, 0.15 + 0.8 * luma_ramp)
                };
                src_pixels.push([rgb[0], rgb[1], rgb[2], 1.0]);
            }
        }

        let (_src_tex, src_pic) = upload_rgba32f(gpu, W, H, &src_pixels);
        let chain = EffectChain::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        )
        .expect("hue curves chain");

        let mut params = BTreeMap::new();
        params.insert("strength".into(), Param::Number(1.0));
        params.insert(
            "hueVsHuePoints".into(),
            Param::Text("[[0.0,0.58],[0.33,0.36],[0.66,0.57]]".into()),
        );
        params.insert(
            "hueVsSatPoints".into(),
            Param::Text("[[0.16,0.20],[0.50,0.78],[0.83,0.75]]".into()),
        );
        params.insert(
            "hueVsLumaPoints".into(),
            Param::Text("[[0.0,0.68],[0.33,0.42],[0.66,0.32]]".into()),
        );
        params.insert(
            "lumaVsSatPoints".into(),
            Param::Text("[[0.0,0.22],[0.50,0.74],[1.0,0.25]]".into()),
        );
        params.insert(
            "satVsSatPoints".into(),
            Param::Text("[[0.0,0.40],[0.50,0.72],[1.0,0.38]]".into()),
        );
        let planned = passes(
            &[Effect {
                id: "hc".into(),
                kind: "gpu-hue-curves".into(),
                enabled: true,
                params,
            }],
            f64::from(W),
            f64::from(H),
            0.0,
        )
        .expect("plan gpu-hue-curves");
        assert_eq!(planned.len(), 1);
        let Pass::Data {
            kind,
            uniforms,
            data,
        } = &planned[0]
        else {
            panic!("expected Data pass for gpu-hue-curves");
        };

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let graded = chain
            .paint(
                &gpu.device,
                &mut enc,
                &src_pic,
                (W, H),
                &[ChainPass::Data {
                    kind,
                    uniforms,
                    data: ChainDataTexture {
                        dimension: DataBinding::D2,
                        key: &data.key,
                        width: data.width,
                        height: data.height,
                        depth: data.depth,
                        rgba16f: &data.rgba16f,
                    },
                }],
            )
            .expect("paint gpu-hue-curves");
        gpu.queue.submit([enc.finish()]);
        let comp = Compositor::new(
            &gpu.device,
            wgpu::TextureFormat::Rgba32Float,
            WorkingFormat::Float32,
        );
        readback_picture_rgba8(
            gpu,
            &comp,
            &graded,
            (W, H),
            wgpu::TextureFormat::Rgba32Float,
            [0, 0, 0],
        )
    });
}

// ---- Scenario 7: Stacked Text Animators + BiDi / CJK / Arabic / Emoji ----

#[test]
fn visual_07_text_animators_bidi_cjk() {
    assert_visual_scenario("text_animators_bidi_cjk", |gpu| {
        let book = closed_book(&[INTER, ARABIC, CJK, EMOJI]);

        // Top line: stacked AE TextAnimators (RampUp position/scale/rotation/tint + Triangle blur + Wiggly).
        let mut animated = style("KINETIC", font("Inter", 34.0, 400), [240, 244, 250]);
        animated.align = HAlign::Center;
        animated.stroke = Some((1.5, [18, 22, 30]));
        animated.animators = vec![
            TextAnimator {
                id: "rise".into(),
                name: "Rise and Tint".into(),
                enabled: true,
                properties: AnimatorProperties {
                    position: Some([0.0, -14.0]),
                    scale: Some([116.0, 116.0]),
                    rotation: Some(10.0),
                    tracking: Some(3.0),
                    fill_color: Some([255, 145, 36]),
                    stroke_color: Some([45, 14, 72]),
                    ..Default::default()
                },
                selectors: vec![TextSelector::Range(RangeSelector {
                    id: "r1".into(),
                    mode: SelectorMode::Add,
                    based_on: SelectorBasis::Characters,
                    units: RangeUnits::Percent,
                    start: 0.0,
                    end: 100.0,
                    offset: 0.0,
                    shape: RangeShape::RampUp,
                    smoothness: 100.0,
                    ease_high: 25.0,
                    ease_low: 15.0,
                    randomize_order: false,
                    random_seed: 0,
                    amount: 100.0,
                })],
            },
            TextAnimator {
                id: "mid_blur".into(),
                name: "Mid Blur".into(),
                enabled: true,
                properties: AnimatorProperties {
                    opacity: Some(70.0),
                    blur: Some(4.5),
                    ..Default::default()
                },
                selectors: vec![TextSelector::Range(RangeSelector {
                    id: "r2".into(),
                    mode: SelectorMode::Add,
                    based_on: SelectorBasis::Characters,
                    units: RangeUnits::Percent,
                    start: 20.0,
                    end: 80.0,
                    offset: 0.0,
                    shape: RangeShape::Triangle,
                    smoothness: 100.0,
                    ease_high: 0.0,
                    ease_low: 0.0,
                    randomize_order: false,
                    random_seed: 0,
                    amount: 100.0,
                })],
            },
            TextAnimator {
                id: "wiggly".into(),
                name: "Wiggle".into(),
                enabled: true,
                properties: AnimatorProperties {
                    position: Some([4.0, 5.0]),
                    rotation: Some(6.0),
                    ..Default::default()
                },
                selectors: vec![TextSelector::Wiggly(WigglySelector {
                    id: "ws1".into(),
                    mode: SelectorMode::Add,
                    based_on: SelectorBasis::Characters,
                    max_amount: 100.0,
                    min_amount: -100.0,
                    wiggles_per_second: 2.0,
                    correlation: 25.0,
                    temporal_phase: 0.0,
                    spatial_phase: 0.0,
                    lock_dimensions: false,
                    random_seed: 42,
                })],
            },
        ];

        let (_, p_anim) = paint_with(&book, &animated, (300.0, 74.0), (10.0, 22.0), 15.0);

        // Bottom line: Unicode BiDi Latin + Arabic + CJK + COLRv1 color emoji.
        let bidi_text =
            "Hi \u{0645}\u{0631}\u{062d}\u{0628}\u{0627} \u{4f60}\u{597d} \u{1F600}\u{1F916}";
        let bidi_style = style(bidi_text, font("Inter", 26.0, 400), [245, 240, 228]);
        let (_, p_bidi) = paint_with(&book, &bidi_style, (304.0, 72.0), (8.0, 108.0), 0.0);

        let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
        let mut draws = vec![TextDraw {
            shape: TextShape::Rect {
                rect: [0.0, 0.0, W as f32, H as f32],
                radius: 0.0,
            },
            color: [20.0 / 255.0, 24.0 / 255.0, 34.0 / 255.0, 1.0],
            shadow: None,
        }];
        draws.extend(p_anim.draws);
        draws.extend(p_bidi.draws);

        let picture = painter
            .paint(&gpu.device, &gpu.queue, &TextPaint { draws }, (W, H))
            .expect("GPU paint text animators and BiDi/CJK/emoji");
        readback_texture_rgba8(gpu, picture.level(0).texture())
    });
}

// ---- Scenario 8: 64-Copy Shape Repeater + Boolean Merge Paths Subtract ----

#[test]
fn visual_08_shape_repeater_boolean_merge() {
    assert_visual_scenario("shape_repeater_boolean_merge", |gpu| {
        let style = ShapeStyle {
            shape: MaskShapeKind::Star {
                points: 5.0,
                inner_radius: 0.45,
            },
            corner_radius: 0.0,
            aspect_locked: true,
            path_closed: true,
            fill_enabled: true,
            fill_color: Some([250, 200, 95]),
            fill_gradient: None,
            stroke_enabled: false,
            stroke_color: None,
            stroke_width: 0.0,
            stroke_cap: StrokeCap::Round,
            stroke_join: StrokeJoin::Round,
            stroke_miter_limit: 4.0,
            trim_start: 0.0,
            trim_end: 100.0,
            trim_offset: 0.0,
            taper_start_width: 100.0,
            taper_end_width: 100.0,
            taper_start_length: 0.0,
            taper_end_length: 0.0,
            live_path_vertices: None,
        };
        let cutout = MaskShapeKind::Circle;
        let tr = ResolvedTransform {
            x: 0.0,
            y: 0.0,
            width: 152.0,
            height: 152.0,
            rotation: 0.0,
            opacity: 1.0,
            corner_radius: 0.0,
            anchor_x: 76.0,
            anchor_y: 76.0,
            flip_horizontal: false,
            flip_vertical: false,
        };
        let mods = vec![
            ShapeModifier::MergePaths(MergePathsModifier {
                enabled: true,
                mode: MergePathsMode::Subtract,
            }),
            ShapeModifier::Repeater(RepeaterModifier {
                enabled: true,
                copies: 64.0,
                offset: 0.0,
                anchor: [0.0, 0.0],
                position: [1.4, 0.0],
                scale: [98.8, 98.8],
                rotation: 5.625,
                start_opacity: 100.0,
                end_opacity: 18.0,
                composite: RepeaterComposite::Above,
            }),
        ];
        let shape_paint = shape_paint_stack(
            &style,
            &[(&cutout, 0.0, 0.0, 56.0, 56.0)],
            &mods,
            &tr,
            (f64::from(W), f64::from(H)),
            1.0,
            1.0,
            false,
            false,
            0.0,
        );
        assert_eq!(shape_paint.draws.len(), 64);

        let mut draws = vec![TextDraw {
            shape: TextShape::Rect {
                rect: [0.0, 0.0, W as f32, H as f32],
                radius: 0.0,
            },
            color: [16.0 / 255.0, 22.0 / 255.0, 34.0 / 255.0, 1.0],
            shadow: None,
        }];
        draws.extend(shape_paint.draws);

        let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
        let picture = painter
            .paint(&gpu.device, &gpu.queue, &TextPaint { draws }, (W, H))
            .expect("GPU paint 64-copy repeater with boolean subtract");
        readback_texture_rgba8(gpu, picture.level(0).texture())
    });
}

// ---- Scenario 9: 3D Camera + Spotlight PCF Shadow from Extruded 3D Text ----

#[test]
fn visual_09_scene3d_lights_and_shadows() {
    assert_visual_scenario("scene3d_lights_and_shadows", |gpu| {
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();

        let book = closed_book(&[INTER_BOLD]);
        let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
        let no_retouch = |_: &mut TextPaint| {};
        let text_kit = TextKit {
            queue: &gpu.queue,
            fonts: &book,
            painter: &text_painter,
            place: &place_text,
            retouch: &no_retouch,
            animate: &text_style_at,
        };

        let project_json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#0a0e16" },
            "timeline": {
                "tracks": [
                    { "id": "t1", "name": "Title3D", "kind": "video", "order": 0, "items": [] },
                    { "id": "t0", "name": "Floor", "kind": "video", "order": 1, "items": [] }
                ],
                "items": [
                    {
                        "id": "floor", "type": "image", "mediaId": "floor_tex", "trackId": "t0",
                        "from": 0, "durationInFrames": 30,
                        "transform": { "x": 0, "y": 0, "width": 520, "height": 520, "rotation": 0, "opacity": 1 },
                        "transform3d": { "is3d": true, "position": [0, 62, 55], "rotation": [-90, 0, 0] }
                    },
                    {
                        "id": "hero_title", "type": "text", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "text": "3D",
                        "fontSize": 68,
                        "fontFamily": "Inter",
                        "fontWeight": "bold",
                        "transform": { "x": 0, "y": 0, "width": 136, "height": 76, "rotation": 0, "opacity": 1 },
                        "transform3d": { "is3d": true, "position": [0, 4, -8], "rotation": [0, 16, 0] },
                        "extrusion": {
                            "depth": 26,
                            "bevelStyle": "convex",
                            "bevelDepth": 3,
                            "bevelSegments": 4,
                            "frontMaterial": { "baseColor": [0.95, 0.80, 0.32, 1.0], "metallic": 0.25, "roughness": 0.35 },
                            "bevelMaterial": { "baseColor": [0.92, 0.72, 0.24, 1.0], "metallic": 0.55, "roughness": 0.28 },
                            "sideMaterial": { "baseColor": [0.48, 0.38, 0.18, 1.0], "metallic": 0.30, "roughness": 0.50 }
                        }
                    }
                ],
                "cameras": [{
                    "id": "cam", "name": "Hero Cam", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [0, -165, -400],
                    "pointOfInterest": [0, 40, 35],
                    "focalLengthMm": 45,
                    "filmSizeMm": 36
                }],
                "lights": [
                    {
                        "id": "key_spot", "name": "Key Spot", "trackId": "t1", "from": 0, "durationInFrames": 30,
                        "kind": "spot",
                        "color": [1.0, 0.98, 0.94],
                        "intensity": 3.4,
                        "falloff": "none",
                        "coneAngleDeg": 78,
                        "coneFeather": 0.18,
                        "castsShadows": true,
                        "shadowDarkness": 0.92,
                        "shadowDiffusion": 1.6,
                        "shadowBias": 0.002,
                        "position": [-60, -330, -170],
                        "target": [10, 62, 48]
                    },
                    {
                        "id": "fill_amb", "name": "Ambient Fill", "trackId": "t1", "from": 0, "durationInFrames": 30,
                        "kind": "ambient",
                        "color": [0.75, 0.85, 1.0],
                        "intensity": 0.10,
                        "castsShadows": false
                    }
                ],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let project = Project::parse(&project_json).expect("parse 3D lights project");

        let mut floor_px = Vec::with_capacity((64 * 64 * 4) as usize);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let tile = ((x / 8 + y / 8) % 2) as u8;
                let c: u8 = if tile == 0 { 228 } else { 196 };
                floor_px.extend_from_slice(&[c, c, c.saturating_add(8), 255]);
            }
        }
        let floor_pic = Picture::upload(&gpu.device, &gpu.queue, &floor_px, (64, 64));
        let pictures = |id: &str| match id {
            "floor_tex" => Some((&floor_pic, (64, 64))),
            _ => None,
        };
        let empty_paths: HashMap<String, PathBuf> = HashMap::new();

        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &pictures,
            place: &place,
            text: Some(&text_kit),
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: Some(&empty_paths),
            node_cache: None,
            svg_cache: None,
            color: None,
        };

        let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visreg scene3d shadows target"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            0,
            (W, H),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("execute 3D lights and shadows");
        let resolved = drawer.resolve(&placed).expect("resolve 3D shadows");
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .expect("composite 3D shadows");
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_texture_rgba8(gpu, &target_tex);
        drop(resolved);
        drop(placed);
        drop(cache);
        assert_eq!(compositor.pool().live_bytes(), 0);
        rgba
    });
}

// ---- Scenario 10: Procedural GLB PBR Metallic-Roughness + Studio IBL ----

#[test]
fn visual_10_scene3d_gltf_pbr() {
    assert_visual_scenario("scene3d_gltf_pbr", |gpu| {
        let sphere_path = temp_asset_path("pbr_sphere", "glb");
        let cube_path = temp_asset_path("pbr_cube", "glb");

        let (sv, si) = procedural_uv_sphere(36.0, 28, 28);
        std::fs::write(
            &sphere_path,
            build_procedural_glb(&sv, &si, [0.85, 0.72, 0.36, 1.0], 0.92, 0.16),
        )
        .expect("write sphere glb");

        let (cv, ci) = procedural_cube(30.0);
        std::fs::write(
            &cube_path,
            build_procedural_glb(&cv, &ci, [0.22, 0.56, 0.88, 1.0], 0.35, 0.42),
        )
        .expect("write cube glb");

        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut cache = Scene3dAssetCache::default();

        let project_json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#0c111b" },
            "timeline": {
                "tracks": [
                    { "id": "t1", "name": "PBR", "kind": "video", "order": 0, "items": [] }
                ],
                "items": [
                    {
                        "id": "gold_sphere", "type": "gltf", "mediaId": "m_sphere", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "scale": 1.0, "iblIntensity": 1.15,
                        "castsShadows": true, "receivesShadows": true,
                        "transform3d": { "is3d": true, "position": [-52, 0, 10], "rotation": [8, 24, 0] }
                    },
                    {
                        "id": "cobalt_cube", "type": "gltf", "mediaId": "m_cube", "trackId": "t1",
                        "from": 0, "durationInFrames": 30,
                        "scale": 1.0, "iblIntensity": 1.0,
                        "castsShadows": true, "receivesShadows": true,
                        "transform3d": { "is3d": true, "position": [56, 4, 24], "rotation": [18, -32, 8] }
                    }
                ],
                "cameras": [{
                    "id": "cam", "name": "Studio Cam", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [0, -35, -310],
                    "pointOfInterest": [0, 0, 15],
                    "focalLengthMm": 50,
                    "filmSizeMm": 36
                }],
                "lights": [
                    {
                        "id": "key_dir", "name": "Key Sun", "trackId": "t1", "from": 0, "durationInFrames": 30,
                        "kind": "directional",
                        "color": [1.0, 0.96, 0.90],
                        "intensity": 2.4,
                        "castsShadows": false,
                        "direction": [0.45, 0.65, 0.60]
                    },
                    {
                        "id": "rim_pt", "name": "Rim Point", "trackId": "t1", "from": 0, "durationInFrames": 30,
                        "kind": "point",
                        "color": [0.40, 0.72, 1.0],
                        "intensity": 2.8,
                        "falloff": "none",
                        "castsShadows": false,
                        "position": [-120, -90, 90]
                    }
                ],
                "transitions": [],
                "keyframes": []
            }
        })
        .to_string();
        let project = Project::parse(&project_json).expect("parse PBR project");
        let pictures = |_: &str| -> Option<(&Picture, (u32, u32))> { None };
        let media_paths = HashMap::from([
            ("m_sphere".to_owned(), sphere_path.clone()),
            ("m_cube".to_owned(), cube_path.clone()),
        ]);

        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &pictures,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: Some(&media_paths),
            node_cache: None,
            svg_cache: None,
            color: None,
        };

        let target_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visreg scene3d gltf pbr target"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            0,
            (W, H),
            false,
            Scene3dViewOptions::default(),
        )
        .expect("execute PBR scene");
        let resolved = drawer.resolve(&placed).expect("resolve PBR scene");
        drawer
            .composite_frame(&mut enc, &target_tex, &resolved, OutputTarget::Sdr)
            .expect("composite PBR scene");
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_texture_rgba8(gpu, &target_tex);
        drop(resolved);
        drop(placed);
        drop(cache);
        let _ = std::fs::remove_file(&sphere_path);
        let _ = std::fs::remove_file(&cube_path);
        assert_eq!(compositor.pool().live_bytes(), 0);
        rgba
    });
}

// ---- Scenario 11: Deterministic 3D GPU Particles at Frame 60 with Camera Parallax ----

#[test]
fn visual_11_gpu_particles_3d_deterministic() {
    assert_visual_scenario("gpu_particles_3d_deterministic", |gpu| {
        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let scene3d = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let mut pass = ParticlePass::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );

        let proj_json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#090d16" },
            "timeline": { "tracks": [], "items": [], "transitions": [], "keyframes": [] }
        })
        .to_string();
        let proj = Project::parse(&proj_json).expect("empty project");
        let scene = Scene::root(&proj);

        let mut sparks = ParticleSystemSpec::sparks();
        sparks.max_particles = 6_000;
        sparks.birth_rate = 3_000.0;
        sparks.lifetime_sec = 2.0;
        sparks.emitter_shape = EmitterShape::Sphere { radius: 34.0 };
        sparks.initial_speed = 95.0;
        sparks.physics.gravity = [0.0, 48.0, 0.0];
        sparks.visual.size_over_life = vec![(0.0, 9.0), (1.0, 3.0)];

        let angle_rad = 24.0f64.to_radians();
        let dist = 410.0;
        let mut cam = Camera3D::with_defaults("parallax", "t0", 0, 120, f64::from(W));
        cam.mode = CameraNodeMode::TwoNode;
        cam.position = [dist * angle_rad.sin(), -28.0, -dist * angle_rad.cos()];
        cam.point_of_interest = [0.0, 0.0, 0.0];
        let camera = evaluate_camera_3d(&scene, &cam, 60);

        let occluder_pic = solid_picture(gpu, [26, 56, 138, 255], (32, 32));
        let occluder = Scene3dQuad::opaque(
            &occluder_pic,
            Mat4::from_translation(Vec3::new(-68.0, 6.0, -110.0)),
            (84.0, 120.0),
        );

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let pic = pass.render_bin_with_particles(
            &gpu.device,
            &gpu.queue,
            &mut enc,
            &scene3d,
            (W, H),
            &camera,
            &[occluder],
            &[ParticleLayerInput::new(&sparks)],
            60,
            30.0,
        );
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_picture_rgba8(gpu, &compositor, &pic, (W, H), format, [9, 13, 22]);
        drop(pic);
        assert_eq!(compositor.pool().live_bytes(), 0);
        rgba
    });
}

// ---- Scenario 12: Puppet Pin ARAP Deformation + Liquify Warp ----

#[test]
fn visual_12_puppet_pin_arap_warp() {
    assert_visual_scenario("puppet_pin_arap_warp", |gpu| {
        // Synthetic character silhouette (head, torso, and two outstretched arms) on transparent canvas.
        let mut src_rgba = vec![0u8; (W * H * 4) as usize];
        for y in 0..H {
            for x in 0..W {
                let idx = ((y * W + x) * 4) as usize;
                let dx_h = x as f32 - 120.0;
                let dy_h = y as f32 - 38.0;
                let in_head = dx_h * dx_h + dy_h * dy_h <= 20.0 * 20.0;
                let in_torso = (94..146).contains(&x) && (56..152).contains(&y);
                let in_arm = (142..246).contains(&x) && (68..96).contains(&y);
                let stripe = ((x / 8 + y / 8) % 2) as u8;
                if in_arm {
                    let c = if stripe == 0 {
                        [235, 68, 56, 255]
                    } else {
                        [250, 132, 74, 255]
                    };
                    src_rgba[idx..idx + 4].copy_from_slice(&c);
                } else if in_head {
                    src_rgba[idx..idx + 4].copy_from_slice(&[246, 206, 152, 255]);
                } else if in_torso {
                    let c = if stripe == 0 {
                        [44, 108, 226, 255]
                    } else {
                        [68, 156, 240, 255]
                    };
                    src_rgba[idx..idx + 4].copy_from_slice(&c);
                }
            }
        }

        let mesh = triangulate_rgba_silhouette(
            &src_rgba,
            W,
            H,
            &PuppetMeshConfig {
                expansion_px: 2.0,
                density: 16,
                alpha_threshold: 0.1,
            },
        )
        .expect("triangulate character silhouette");
        assert!(mesh.is_watertight_manifold());

        let pins = vec![
            PuppetPin::position("torso_top", [120.0, 64.0], [120.0, 64.0]),
            PuppetPin::position("torso_bot", [120.0, 144.0], [120.0, 144.0]),
            PuppetPin::starch("torso_rigid", [120.0, 104.0], 8.0, 48.0),
            PuppetPin::bend("elbow_bend", [176.0, 82.0], 18.0, 1.0),
            PuppetPin::position("hand_pos", [238.0, 82.0], [164.0, 128.0]),
            PuppetPin::overlap("hand_depth", [238.0, 82.0], 12.0, 72.0),
        ];

        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let pool = compositor.pool().clone();
        let pass = WarpPass::new(&gpu.device, format, WorkingFormat::Float16, pool.clone());

        let src_pic = Picture::upload(&gpu.device, &gpu.queue, &src_rgba, (W, H));
        let mut solver = PuppetArapSolver::new(mesh, &pins);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (puppet_tex, _) = pass
            .render_puppet_with_solver(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &src_pic,
                (W, H),
                &mut solver,
                &pins,
                14,
                PuppetRenderOptions::default(),
            )
            .expect("ARAP puppet render");

        let puppet_pic = Picture::from_view(puppet_tex.texture().create_view(&Default::default()));
        let liquify_spec = LiquifySpec {
            grid_width: 64,
            grid_height: 36,
            strokes: vec![
                LiquifyStroke {
                    brush: LiquifyBrush::Push,
                    points: vec![[0.38, 0.22], [0.46, 0.16]],
                    radius: 0.14,
                    pressure: 0.85,
                    feather: 0.55,
                },
                LiquifyStroke {
                    brush: LiquifyBrush::TwirlCw,
                    points: vec![[0.54, 0.65]],
                    radius: 0.16,
                    pressure: 0.75,
                    feather: 0.5,
                },
            ],
            distortion_scale: 1.0,
        };
        let liquified_tex = pass
            .execute_stack(
                &gpu.device,
                &gpu.queue,
                &mut enc,
                &puppet_pic,
                (W, H),
                &[WarpOp::Liquify {
                    spec: liquify_spec,
                    filter: LiquifyFilterMode::Bicubic,
                }],
            )
            .expect("liquify warp")
            .expect("liquify output");
        gpu.queue.submit([enc.finish()]);

        let final_pic =
            Picture::from_view(liquified_tex.texture().create_view(&Default::default()));
        let rgba =
            readback_picture_rgba8(gpu, &compositor, &final_pic, (W, H), format, [23, 28, 38]);
        drop(final_pic);
        drop(liquified_tex);
        drop(puppet_pic);
        drop(puppet_tex);
        assert_eq!(pool.live_bytes(), 0);
        rgba
    });
}

// ---- Scenario 13: Planar 4-Corner Tracking + Perspective PinWarper Replacement ----

fn make_textured_gray(width: u32, height: u32) -> GrayFrame {
    let w = width as usize;
    let h = height as usize;
    let mut data = vec![0.0f32; w * h];
    let inv_w = 1.0 / width as f64;
    let inv_h = 1.0 / height as f64;
    for y in 0..h {
        let yf = y as f64;
        let ny = yf * inv_h;
        for x in 0..w {
            let xf = x as f64;
            let nx = xf * inv_w;
            let w1 = (xf * 0.08 + yf * 0.05).sin() * (xf * 0.04 - yf * 0.09).cos();
            let w2 = (xf * 0.17 - yf * 0.12).sin() * 0.5;
            let w3 = ((nx * 14.0).sin() * (ny * 10.0).cos()) * 0.45;
            let r1 = ((nx - 0.46).powi(2) + (ny - 0.48).powi(2)) * 24.0;
            let val = 0.5 + 0.18 * w1 + 0.14 * w2 + 0.12 * w3 + 0.16 * (-r1).exp();
            data[y * w + x] = val.clamp(0.04, 0.96) as f32;
        }
    }
    GrayFrame::from_luma_f32(width, height, data).expect("textured gray frame")
}

fn perspective_quad_homography(
    ref_quad: &[[f64; 2]; 4],
    tx: f64,
    ty: f64,
    yaw_deg: f64,
    pitch_deg: f64,
    roll_deg: f64,
    focal: f64,
) -> ([f64; 9], [[f64; 2]; 4]) {
    let cx = 0.25 * (ref_quad[0][0] + ref_quad[1][0] + ref_quad[2][0] + ref_quad[3][0]);
    let cy = 0.25 * (ref_quad[0][1] + ref_quad[1][1] + ref_quad[2][1] + ref_quad[3][1]);
    let (sy, cy_a) = yaw_deg.to_radians().sin_cos();
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    let (sr, cr) = roll_deg.to_radians().sin_cos();

    let r00 = cr * cy_a - sr * sp * sy;
    let r01 = -sr * cp;
    let r10 = sr * cy_a + cr * sp * sy;
    let r11 = cr * cp;
    let r20 = -cp * sy;
    let r21 = sp;

    let mut dst_quad = [[0.0; 2]; 4];
    for i in 0..4 {
        let lx = ref_quad[i][0] - cx;
        let ly = ref_quad[i][1] - cy;
        let x3 = r00 * lx + r01 * ly;
        let y3 = r10 * lx + r11 * ly;
        let z3 = focal + (r20 * lx + r21 * ly);
        let proj = focal / z3;
        dst_quad[i] = [cx + tx + x3 * proj, cy + ty + y3 * proj];
    }
    let hm = homography_from_quads(ref_quad, &dst_quad).expect("perspective homography");
    (hm, dst_quad)
}

#[test]
fn visual_13_planar_pin_tracking() {
    assert_visual_scenario("planar_pin_tracking", |gpu| {
        let base = make_textured_gray(W, H);
        let ref_quad = [[76.0, 34.0], [244.0, 34.0], [244.0, 146.0], [76.0, 146.0]];

        // Track a 5-frame perspective camera move end-to-end through `track_planar_sequence`.
        let steps = 5usize;
        let mut frames = Vec::with_capacity(steps);
        let mut last_gt_quad = ref_quad;
        for f in 0..steps {
            let t = f as f64 / (steps - 1) as f64;
            let (hm, quad) = perspective_quad_homography(
                &ref_quad,
                14.0 * t,
                -8.0 * t,
                22.0 * t,
                -14.0 * t,
                9.0 * t,
                340.0,
            );
            frames.push(warp_frame_homography(&base, &hm).expect("warp planar frame"));
            last_gt_quad = quad;
        }

        let curve = track_planar_sequence(
            &frames,
            0,
            0,
            ref_quad,
            TrackDirection::Forward,
            &PlanarTrackConfig::default(),
        )
        .expect("track planar sequence");
        let tracked_quad = curve.samples.last().expect("last tracked sample").quad;
        for i in 0..4 {
            let err = (tracked_quad[i][0] - last_gt_quad[i][0])
                .hypot(tracked_quad[i][1] - last_gt_quad[i][1]);
            assert!(
                err < 2.5,
                "planar tracker corner {i} diverged by {err:.2} px"
            );
        }

        // Convert tracked gray background into RGBA plate.
        let bg_gray = frames.last().unwrap();
        let bg_rgba: Vec<u8> = bg_gray
            .data
            .iter()
            .flat_map(|&l| {
                let v = (l * 165.0).round().clamp(0.0, 255.0) as u8;
                [v / 2 + 18, v / 2 + 24, v / 2 + 34, 255]
            })
            .collect();
        let bg_pic = Picture::upload(&gpu.device, &gpu.queue, &bg_rgba, (W, H));

        // Build crisp graphic replacement card to perspective-pin onto the tracked quad.
        let (cw, ch) = (160u32, 100u32);
        let mut card = Vec::with_capacity((cw * ch * 4) as usize);
        for y in 0..ch {
            for x in 0..cw {
                let border = x < 6 || x >= cw - 6 || y < 6 || y >= ch - 6;
                let diag = ((x as i32 - y as i32).abs() < 10)
                    || (((cw - 1 - x) as i32 - y as i32).abs() < 10);
                let px = if border {
                    [255, 224, 92, 255]
                } else if diag {
                    [240, 82, 68, 255]
                } else {
                    let g = ((x * 200) / cw) as u8;
                    let b = ((y * 220) / ch) as u8;
                    [34, 52 + g / 2, 120 + b / 2, 255]
                };
                card.extend_from_slice(&px);
            }
        }
        let card_pic = Picture::upload(&gpu.device, &gpu.queue, &card, (cw, ch));

        let pin = corner_pin_from_quad(&tracked_quad, [0.0, 0.0], [f64::from(W), f64::from(H)]);
        let mut mesh = pin_mesh(f64::from(W), f64::from(H), &pin, (0.0, 0.0)).expect("pin mesh");
        mesh.src_rect = [0.0, 0.0, cw as f32, ch as f32];

        let format = wgpu::TextureFormat::Rgba16Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
        let warper = PinWarper::with_pool(&gpu.device, format, compositor.pool().clone());

        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visreg planar pin target"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let warped = warper.warp(&gpu.device, &mut enc, &card_pic, &mesh, (W, H));
        let full = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, W as f32, H as f32],
            viewport: [0.0, 0.0, W as f32, H as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        compositor.encode_layers(
            &gpu.device,
            &mut enc,
            &out_tex,
            [13, 18, 26],
            &[(full.clone(), &bg_pic, None), (full, &warped, None)],
        );
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_texture_rgba8(gpu, &out_tex);
        drop(warped);
        assert_eq!(compositor.pool().live_bytes(), 0);
        rgba
    });
}

// ---- Scenario 14: Upgraded Chroma Keyer (Spill + Choke) & Luma Keyer ----

#[test]
fn visual_14_chroma_and_luma_keyer() {
    assert_visual_scenario("chroma_and_luma_keyer", |gpu| {
        let format = wgpu::TextureFormat::Rgba32Float;
        let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
        let chain = EffectChain::with_pool(
            &gpu.device,
            format,
            WorkingFormat::Float32,
            compositor.pool().clone(),
        )
        .expect("keyer effect chain");

        // Colorful sunset backdrop.
        let mut bg_px = Vec::with_capacity((W * H) as usize);
        for y in 0..H {
            for x in 0..W {
                let u = x as f32 / W as f32;
                let v = y as f32 / H as f32;
                let r = (0.14 + 0.68 * v + 0.14 * u).clamp(0.0, 1.0);
                let g = (0.16 + 0.36 * (1.0 - (v - 0.55).abs() * 1.8)).clamp(0.0, 1.0);
                let b = (0.42 + 0.40 * (1.0 - v)).clamp(0.0, 1.0);
                bg_px.push([r, g, b, 1.0]);
            }
        }
        let (_bg_tex, bg_pic) = upload_rgba32f(gpu, W, H, &bg_px);

        // Left subject on chroma green screen with green-spill fringe.
        let mut green_px = vec![[0.02f32, 0.96, 0.04, 1.0]; (W * H) as usize];
        for y in 0..H {
            for x in 0..W {
                let dx = x as f32 - 84.0;
                let dy = y as f32 - 90.0;
                let dist = dx.hypot(dy);
                let idx = (y * W + x) as usize;
                if dist < 44.0 {
                    // Clean warm subject interior.
                    green_px[idx] = [0.88, 0.24, 0.22, 1.0];
                } else if dist < 50.0 {
                    // Subject edge with strong green spill.
                    green_px[idx] = [0.42, 0.72, 0.24, 1.0];
                } else if dist < 54.0 {
                    // Semi-transparent feathered green-screen fringe.
                    green_px[idx] = [0.22, 0.80, 0.12, 1.0];
                }
            }
        }
        let (_green_tex, green_pic) = upload_rgba32f(gpu, W, H, &green_px);

        // Right subject on dark matte for luma key.
        let mut luma_px = vec![[0.03f32, 0.03, 0.04, 1.0]; (W * H) as usize];
        for y in 0..H {
            for x in 0..W {
                let dx = x as f32 - 236.0;
                let dy = y as f32 - 90.0;
                let dist = dx.hypot(dy);
                let idx = (y * W + x) as usize;
                if dist < 56.0 {
                    let ring = (1.0 - dist / 56.0).clamp(0.0, 1.0);
                    let intensity = (0.12 + 0.95 * ring.powf(0.7)).clamp(0.0, 1.0);
                    luma_px[idx] = [intensity * 0.95, intensity * 0.88, intensity * 0.45, 1.0];
                }
            }
        }
        let (_luma_tex, luma_pic) = upload_rgba32f(gpu, W, H, &luma_px);

        let mut ck_params = BTreeMap::new();
        ck_params.insert("keyColor".into(), Param::Text("green".into()));
        ck_params.insert("tolerance".into(), Param::Number(0.24));
        ck_params.insert("screenSoftness".into(), Param::Number(0.32));
        ck_params.insert("clipBlack".into(), Param::Number(0.05));
        ck_params.insert("clipWhite".into(), Param::Number(0.95));
        ck_params.insert("edgeChoke".into(), Param::Number(0.35));
        ck_params.insert("spillSuppression".into(), Param::Number(0.85));
        ck_params.insert("viewMode".into(), Param::Text("final".into()));
        let ck_planned = passes(
            &[Effect {
                id: "ck".into(),
                kind: "gpu-chroma-key".into(),
                enabled: true,
                params: ck_params,
            }],
            f64::from(W),
            f64::from(H),
            0.0,
        )
        .expect("plan gpu-chroma-key");

        let mut lk_params = BTreeMap::new();
        lk_params.insert("thresholdLow".into(), Param::Number(0.24));
        lk_params.insert("thresholdHigh".into(), Param::Number(0.58));
        lk_params.insert("softness".into(), Param::Number(0.08));
        lk_params.insert("invert".into(), Param::Bool(false));
        lk_params.insert("viewMode".into(), Param::Text("final".into()));
        let lk_planned = passes(
            &[Effect {
                id: "lk".into(),
                kind: "gpu-luma-key".into(),
                enabled: true,
                params: lk_params,
            }],
            f64::from(W),
            f64::from(H),
            0.0,
        )
        .expect("plan gpu-luma-key");

        let Pass::Single {
            kind: ck_kind,
            uniforms: ck_u,
        } = &ck_planned[0]
        else {
            panic!("expected Single pass for gpu-chroma-key");
        };
        let Pass::Single {
            kind: lk_kind,
            uniforms: lk_u,
        } = &lk_planned[0]
        else {
            panic!("expected Single pass for gpu-luma-key");
        };

        let out_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visreg keyer composite target"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let keyed_chroma = chain
            .paint(
                &gpu.device,
                &mut enc,
                &green_pic,
                (W, H),
                &[ChainPass::Single {
                    kind: ck_kind,
                    uniforms: ck_u,
                }],
            )
            .expect("paint chroma key");
        let keyed_luma = chain
            .paint(
                &gpu.device,
                &mut enc,
                &luma_pic,
                (W, H),
                &[ChainPass::Single {
                    kind: lk_kind,
                    uniforms: lk_u,
                }],
            )
            .expect("paint luma key");

        let full = LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, W as f32, H as f32],
            viewport: [0.0, 0.0, W as f32, H as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: Default::default(),
        };
        compositor.encode_layers(
            &gpu.device,
            &mut enc,
            &out_tex,
            [0, 0, 0],
            &[
                (full.clone(), &bg_pic, None),
                (full.clone(), &keyed_chroma, None),
                (full, &keyed_luma, None),
            ],
        );
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_texture_rgba8(gpu, &out_tex);
        drop(keyed_chroma);
        drop(keyed_luma);
        assert_eq!(compositor.pool().live_bytes(), 0);
        rgba
    });
}

// ---- Perturbation Failure & Highlighted Diff PNG Verification ----

#[test]
fn perturbation_fails_loudly_and_writes_highlighted_diff_png() {
    let shared = shared_gpu();
    let gpu = &shared.gpu;
    let backend = backend_name(gpu);

    // Render a real fast scene to obtain a realistic baseline frame.
    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "visreg-perturb",
        "name": "Perturbation Check",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#162030" },
        "timeline": {
            "tracks": [track("t1", 0, true)],
            "items": [{
                "id": "disc", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
                "shapeType": "circle", "fillColor": "#e86a42",
                "transform": { "x": 0, "y": 0, "width": 110, "height": 110, "rotation": 0, "opacity": 1.0 }
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();

    let baseline_rgba = render_project_frame(gpu, &project, HashMap::new(), 0);
    let scratch_dir = std::env::temp_dir().join(format!(
        "editor-visual-regression-perturb-{}",
        std::process::id()
    ));
    let baseline_path = scratch_dir.join("perturbation_probe.png");
    save_rgba_png(&baseline_path, W, H, &baseline_rgba);

    // Perturb a visible 24x24 patch in the middle of the frame by +48 on RGB channels.
    let mut perturbed = baseline_rgba.clone();
    for y in (H / 2 - 12)..(H / 2 + 12) {
        for x in (W / 2 - 12)..(W / 2 + 12) {
            let off = ((y * W + x) * 4) as usize;
            perturbed[off] = perturbed[off].saturating_add(48);
            perturbed[off + 1] = perturbed[off + 1].saturating_add(48);
            perturbed[off + 2] = perturbed[off + 2].saturating_add(48);
        }
    }

    let out_diff_dir = diff_output_dir();
    let err = compare_frame_against_baseline(
        "perturbation_probe",
        backend,
        &baseline_path,
        &out_diff_dir,
        W,
        H,
        &perturbed,
    )
    .expect_err("perturbed frame must fail visual comparison loudly");

    assert!(
        err.metrics.max_channel_delta >= 40,
        "expected large max_channel_delta, got {}",
        err.metrics.max_channel_delta
    );
    assert!(
        err.diff_path.is_file(),
        "expected highlighted diff PNG at {}",
        err.diff_path.display()
    );
    let file_len = std::fs::metadata(&err.diff_path)
        .expect("diff png metadata")
        .len();
    assert!(
        file_len > 256,
        "diff PNG unexpectedly small: {file_len} bytes"
    );

    let (dw, dh, diff_rgba) =
        load_rgba_png(&err.diff_path).expect("diff PNG must decode cleanly as RGBA8");
    assert_eq!(
        (dw, dh),
        (W * 3, H),
        "diff PNG must be 3-panel side-by-side"
    );

    // Verify red highlight pixels exist inside the right-most diff panel at the perturbed patch.
    let red_highlighted = ((H / 2 - 12)..(H / 2 + 12))
        .flat_map(|y| ((W / 2 - 12)..(W / 2 + 12)).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let off = ((y * dw + (2 * W + x)) * 4) as usize;
            diff_rgba[off] >= 200 && diff_rgba[off + 1] < 60 && diff_rgba[off + 2] < 60
        })
        .count();
    assert!(
        red_highlighted >= 400,
        "expected bright red diff highlight on perturbed patch, got {red_highlighted} px"
    );

    println!("\nPERTURBATION_DIFF {}", err.diff_path.display());

    let _ = std::fs::remove_dir_all(&scratch_dir);
}
