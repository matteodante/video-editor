use crate::{EngineDevice, files_of, reason, registered_color_spaces, registered_stage_provider};
use editor_core::project::RenderProject;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[napi(object)]
pub struct RenderFrameResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
}

/// `require_providers` runs with export semantics: omits guide layers, uses export sampling, and
/// fails on a clip whose stabilization or input color has no provider or whose cleaned piece cannot
/// be read. Without it, the frame renders as in the preview.
#[napi]
pub fn render_project_frame(
    project_json: String,
    frame: u32,
    out_path: String,
    media: Option<HashMap<String, String>>,
    require_providers: Option<bool>,
) -> Result<RenderFrameResultJs> {
    use editor_core::lottie::LottieTiming;
    use editor_core::project::Content;
    use editor_engine::kits::{Effects, Texts, Transitions};
    use editor_engine::lottie::LottieKit;
    use editor_engine::scene::{FrameDrawer, VideoKit, place};
    use editor_engine::video::Videos;
    use editor_gpu::compositing::pin::PinWarper;
    use editor_gpu::compositing::{Compositor, Picture};
    use editor_gpu::interop::Importer;

    let project = RenderProject::parse(&project_json).map_err(|e| reason(e.0))?;
    let mut merged = project.media.clone();
    if let Some(m) = media {
        merged.extend(m);
    }
    let mut resolved_media = files_of(Some(merged));

    let dev = EngineDevice::new().map_err(reason)?;
    let gpu = &dev.gpu;
    let importer = Importer::new(gpu).map_err(reason)?;

    let mut videos_used = HashMap::new();
    let mut pictures = HashMap::new();
    let mut lottie_files = HashMap::new();
    let layers_iter = project.layers().iter().chain(
        project
            .compositions
            .values()
            .flat_map(|c| c.timeline.layers()),
    );
    let svg_targets = editor_engine::svg_targets::project_svg_target_sizes(&project, None);
    for layer in layers_iter {
        match &layer.content {
            Content::Video { media_id, .. } => {
                let file = resolved_media
                    .get(media_id)
                    .ok_or_else(|| reason(format!("the media `{media_id}` has no file path")))?;
                videos_used.insert(media_id.clone(), file.clone());
            }
            Content::Image { media_id, .. } => {
                if !pictures.contains_key(media_id) {
                    let file = resolved_media.get(media_id).ok_or_else(|| {
                        reason(format!("the media `{media_id}` has no file path"))
                    })?;
                    let (rgba, size) = editor_engine::svg_targets::read_project_picture(
                        &svg_targets,
                        media_id,
                        file,
                    )
                    .map_err(reason)?;
                    pictures.insert(
                        media_id.clone(),
                        (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
                    );
                }
            }
            Content::Lottie { media_id, .. } => {
                let file = resolved_media
                    .get(media_id)
                    .ok_or_else(|| reason(format!("the media `{media_id}` has no file path")))?;
                lottie_files.insert(media_id.clone(), file.clone());
            }
            _ => continue,
        }
    }

    // Match working texture format to the adapter's capabilities (`Rgba16Float` when
    // `FLOAT32_FILTERABLE` is unavailable) and widen to f32 only at CPU readback.
    let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
    let videos =
        Videos::new(&gpu.device, &gpu.queue, &importer, videos_used).with_working_format(working);
    let color =
        editor_engine::color_kit::kit_for(&gpu.device, &project, &videos).map_err(reason)?;
    editor_engine::color_kit::insert_color_config_path(&project, &mut resolved_media);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
        videos.frame_from_path(e, l, k, p, t)
    };
    let orig_path = |m: &str| resolved_media.get(m).cloned();
    let stage_provider = registered_stage_provider();
    let format = editor_engine::export::rgba_canvas_format(&gpu.device, working);
    let retime = editor_engine::retime::RetimePasses::new(working);
    let export_mode = require_providers.unwrap_or(false);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: stage_provider.as_deref(),
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: export_mode,
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format, working);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool_and_color_spaces(
        &gpu.device,
        format,
        working,
        pool.clone(),
        registered_color_spaces(),
    )
    .map_err(reason)?;
    let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
        editor_engine::kits::plan_effects_for_color(color.as_ref(), fx, w, h, t)
    };
    let effect_kit = effects.kit_with_plan(&effect_plan);
    let texts = Texts::with_font_book(
        &gpu.device,
        format,
        editor_engine::fonts::BundledFontBook::shared().clone(),
    );
    let text_kit = texts.kit(&gpu.queue);
    let lotties = LottieKit::new(lottie_files);
    let lottie_frames =
        |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
            lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
        };
    let transitions =
        Transitions::with_pool(&gpu.device, format, working, pool.clone()).map_err(reason)?;
    let transition_kit = transitions.kit();
    let scene_passes =
        editor_engine::render_graph::PersistentScenePasses::new(format, working, pool.clone());
    let pin = PinWarper::with_pool(&gpu.device, format, pool);
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: Some(&lottie_frames),
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
        media_paths: Some(&resolved_media),
        node_cache: None,
        svg_cache: None,
        color: color.as_ref(),
    };

    let (width, height) = (project.width.max(2), project.height.max(2));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = match drawer.layers_with_passes(
        &mut encoder,
        i64::from(frame),
        (project.width, project.height),
        export_mode,
        Default::default(),
        Some(&scene_passes),
    ) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(reason(format!("frame {frame}: {e}")));
        }
    };
    let resolved = match drawer.resolve(&placed) {
        Ok(r) => r,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(reason(e));
        }
    };

    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mcp render canvas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    drawer
        .composite_frame(
            &mut encoder,
            &canvas,
            &resolved,
            editor_engine::color_kit::OutputTarget::Sdr,
        )
        .map_err(reason)?;
    let bpp = editor_engine::export::readback_bytes_per_pixel(format);
    let row = (u64::from(width) * u64::from(bpp)).next_multiple_of(256) as u32;
    let size = u64::from(row) * u64::from(height);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mcp render readback"),
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    videos.retire(&gpu.queue);

    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(reason)?;
    rx.recv().map_err(reason)?.map_err(reason)?;
    let data = slice.get_mapped_range().map_err(reason)?;
    let rgba_f32 =
        editor_engine::export::decode_rgba_readback_to_f32(format, &data, width, height, row);
    let pixels: Vec<u8> = rgba_f32
        .into_iter()
        .map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
        .collect();
    let layer_count = resolved.len() as u32;
    drop(data);
    buffer.unmap();

    let out = PathBuf::from(&out_path);
    editor_media::picture::write_rgba8_png(&out, width, height, &pixels).map_err(reason)?;
    Ok(RenderFrameResultJs {
        path: out_path,
        width,
        height,
        layers: layer_count,
    })
}

#[napi(object)]
pub struct CollectProjectRequestJs {
    pub project_json: String,
    pub destination_dir: String,
    pub mode: String,
    pub handle_frames: Option<u32>,
    pub media_files: Option<HashMap<String, String>>,
    pub extra_sidecars: Option<Vec<String>>,
}

#[napi(object)]
pub struct CollectManifestEntryJs {
    pub id: String,
    pub kind: String,
    pub source_path: String,
    pub relative_path: String,
    pub bytes: f64,
    pub sha256: String,
    pub trimmed: bool,
    pub handle_frames: u32,
    pub trim_start_frame: Option<i64>,
    pub trim_end_frame: Option<i64>,
    pub trim_offset_frames: i64,
}

#[napi(object)]
pub struct CollectProjectSummaryJs {
    pub destination_dir: String,
    pub project_path: String,
    pub manifest_path: String,
    pub mode: String,
    pub handle_frames: u32,
    pub total_bytes: f64,
    pub collected_count: u32,
    pub trimmed_count: u32,
    pub entries: Vec<CollectManifestEntryJs>,
}

#[napi]
pub fn collect_project_files(request: CollectProjectRequestJs) -> Result<CollectProjectSummaryJs> {
    use editor_engine::project_collect::{
        CollectAssetKind, CollectMode, CollectOptions, collect_project_files as run_collect,
    };

    let mode = match request.mode.as_str() {
        "full" => CollectMode::Full,
        "trimmed" => CollectMode::Trimmed,
        other => {
            return Err(reason(format!(
                "unknown collect mode `{other}` (expected `full` or `trimmed`)"
            )));
        }
    };
    let options = CollectOptions {
        destination_dir: PathBuf::from(request.destination_dir),
        mode,
        handle_frames: request.handle_frames.unwrap_or(24),
        extra_sidecars: request
            .extra_sidecars
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect(),
    };
    let media_map = files_of(request.media_files);
    let summary = run_collect(&request.project_json, &media_map, &options).map_err(reason)?;
    let kind_str = |k: CollectAssetKind| match k {
        CollectAssetKind::Media => "media",
        CollectAssetKind::Lut => "lut",
        CollectAssetKind::Ocio => "ocio",
        CollectAssetKind::Shadow => "shadow",
        CollectAssetKind::Sidecar => "sidecar",
    };
    Ok(CollectProjectSummaryJs {
        destination_dir: summary.destination_dir,
        project_path: summary.project_path,
        manifest_path: summary.manifest_path,
        mode: match summary.mode {
            CollectMode::Full => "full".to_owned(),
            CollectMode::Trimmed => "trimmed".to_owned(),
        },
        handle_frames: summary.handle_frames,
        total_bytes: summary.total_bytes as f64,
        collected_count: summary.collected_count as u32,
        trimmed_count: summary.trimmed_count as u32,
        entries: summary
            .manifest
            .entries
            .into_iter()
            .map(|e| CollectManifestEntryJs {
                id: e.id,
                kind: kind_str(e.kind).to_owned(),
                source_path: e.source_path,
                relative_path: e.relative_path,
                bytes: e.bytes as f64,
                sha256: e.sha256,
                trimmed: e.trimmed,
                handle_frames: e.handle_frames,
                trim_start_frame: e.trim_start_frame,
                trim_end_frame: e.trim_end_frame,
                trim_offset_frames: e.trim_offset_frames,
            })
            .collect(),
    })
}

#[napi(object)]
#[derive(Clone, Debug)]
pub struct ShotColorMatchJs {
    pub slope_r: f64,
    pub slope_g: f64,
    pub slope_b: f64,
    pub offset_r: f64,
    pub offset_g: f64,
    pub offset_b: f64,
    pub power_r: f64,
    pub power_g: f64,
    pub power_b: f64,
    pub saturation: f64,
    pub lift: Vec<f64>,
    pub gamma: Vec<f64>,
    pub gain: Vec<f64>,
    pub source_luma_mean: f64,
    pub reference_luma_mean: f64,
    pub sample_count: u32,
}

#[napi]
pub fn compute_shot_color_match(
    source_rgba: Buffer,
    reference_rgba: Buffer,
) -> Result<ShotColorMatchJs> {
    if source_rgba.len() < 4 || !source_rgba.len().is_multiple_of(4) {
        return Err(Error::from_reason(
            "source_rgba must be a non-empty RGBA8 buffer",
        ));
    }
    if reference_rgba.len() < 4 || !reference_rgba.len().is_multiple_of(4) {
        return Err(Error::from_reason(
            "reference_rgba must be a non-empty RGBA8 buffer",
        ));
    }
    let result = editor_engine::color_match::compute_shot_color_match_rgba8(
        source_rgba.as_ref(),
        reference_rgba.as_ref(),
    );
    Ok(ShotColorMatchJs {
        slope_r: f64::from(result.cdl.slope[0]),
        slope_g: f64::from(result.cdl.slope[1]),
        slope_b: f64::from(result.cdl.slope[2]),
        offset_r: f64::from(result.cdl.offset[0]),
        offset_g: f64::from(result.cdl.offset[1]),
        offset_b: f64::from(result.cdl.offset[2]),
        power_r: f64::from(result.cdl.power[0]),
        power_g: f64::from(result.cdl.power[1]),
        power_b: f64::from(result.cdl.power[2]),
        saturation: f64::from(result.cdl.saturation),
        lift: result.lift.into_iter().map(f64::from).collect(),
        gamma: result.gamma.into_iter().map(f64::from).collect(),
        gain: result.gain.into_iter().map(f64::from).collect(),
        source_luma_mean: f64::from(result.source_luma_mean),
        reference_luma_mean: f64::from(result.reference_luma_mean),
        sample_count: result.sample_count,
    })
}

#[cfg(test)]
mod tests {
    use super::render_project_frame;

    #[test]
    fn render_project_frame_omits_guide_layers_only_in_export_mode() {
        let project_json = r##"{
            "schemaVersion": "2.1",
            "id": "guide-parity",
            "name": "guide-parity",
            "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{
                    "id": "guide-rect",
                    "type": "shape",
                    "shapeType": "rectangle",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 10,
                    "fillColor": "#ff0000",
                    "isGuide": true,
                    "transform": { "x": 0, "y": 0, "width": 64, "height": 64 }
                }],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##;
        let dir = std::env::temp_dir().join(format!("bridge-guide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let preview_path = dir.join("preview.png");
        let export_path = dir.join("export.png");

        let preview = render_project_frame(
            project_json.to_owned(),
            0,
            preview_path.to_string_lossy().into_owned(),
            None,
            None,
        )
        .expect("preview frame");
        let exported = render_project_frame(
            project_json.to_owned(),
            0,
            export_path.to_string_lossy().into_owned(),
            None,
            Some(true),
        )
        .expect("export-mode frame");

        assert_eq!(preview.layers, 1, "preview mode must draw guide layers");
        assert_eq!(
            exported.layers, 0,
            "export mode (require_providers=true) must omit guide layers"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
