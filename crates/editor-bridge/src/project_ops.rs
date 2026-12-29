use crate::{files_of, reason, registered_color_spaces, registered_stage_provider};
use editor_core::project::RenderProject;
use editor_engine::api::{SingleFrameRenderOptions, render_single_frame};
use editor_gpu::device::Gpu;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;
use std::path::PathBuf;

#[napi(object)]
pub struct RenderFrameResultJs {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
}

pub struct RenderProjectFrameTask {
    project_json: String,
    frame: u32,
    out_path: String,
    media: Option<HashMap<String, String>>,
    require_providers: Option<bool>,
    output_width: Option<u32>,
    output_height: Option<u32>,
}

impl Task for RenderProjectFrameTask {
    type Output = RenderFrameResultJs;
    type JsValue = RenderFrameResultJs;

    fn compute(&mut self) -> Result<Self::Output> {
        render_project_frame_impl(
            &self.project_json,
            self.frame,
            &self.out_path,
            self.media.clone(),
            self.require_providers.unwrap_or(false),
            self.output_width,
            self.output_height,
        )
    }

    fn resolve(&mut self, _env: Env, output: Self::Output) -> Result<Self::JsValue> {
        Ok(output)
    }
}

/// `require_providers` runs with export semantics: omits guide layers, uses export sampling, and
/// fails on a clip whose stabilization or input color has no provider or whose cleaned piece cannot
/// be read. Without it, the frame renders as in the preview.
///
/// Optional `output_width` / `output_height` render directly at the requested canvas size (e.g.
/// `320×180` project covers) while reusing the process-shared GPU device.
#[napi]
#[allow(
    clippy::too_many_arguments,
    reason = "N-API flat positional JS arguments"
)]
pub fn render_project_frame(
    project_json: String,
    frame: u32,
    out_path: String,
    media: Option<HashMap<String, String>>,
    require_providers: Option<bool>,
    output_width: Option<u32>,
    output_height: Option<u32>,
) -> AsyncTask<RenderProjectFrameTask> {
    AsyncTask::new(RenderProjectFrameTask {
        project_json,
        frame,
        out_path,
        media,
        require_providers,
        output_width,
        output_height,
    })
}

pub(crate) fn render_project_frame_impl(
    project_json: &str,
    frame: u32,
    out_path: &str,
    media: Option<HashMap<String, String>>,
    export_mode: bool,
    output_width: Option<u32>,
    output_height: Option<u32>,
) -> Result<RenderFrameResultJs> {
    let project = RenderProject::parse(project_json).map_err(|e| reason(e.0))?;
    let mut merged = project.media.clone();
    if let Some(m) = media {
        merged.extend(m);
    }
    let resolved_media = files_of(Some(merged));
    let gpu = Gpu::shared(false).map_err(reason)?;
    let missing_media = |media_id: &str| format!("the media `{media_id}` has no file path");
    let stage_provider = registered_stage_provider();
    let rendered = render_single_frame(
        &gpu,
        &project,
        resolved_media,
        SingleFrameRenderOptions {
            frame: i64::from(frame),
            output_width,
            output_height,
            omit_guide_layers: export_mode,
            require_providers: export_mode,
            missing_media: Some(&missing_media),
            stage_provider: stage_provider.as_deref(),
            color_spaces: registered_color_spaces(),
            font_book: editor_engine::fonts::BundledFontBook::shared().clone(),
            node_cache: None,
        },
    )
    .map_err(reason)?;

    let out = PathBuf::from(out_path);
    editor_media::picture::write_rgba8_png(&out, rendered.width, rendered.height, &rendered.rgba8)
        .map_err(reason)?;
    Ok(RenderFrameResultJs {
        path: out_path.to_owned(),
        width: rendered.width,
        height: rendered.height,
        layers: rendered.layer_count as u32,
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
    use super::render_project_frame_impl;
    use editor_engine::api::resolve_render_dimensions;

    #[test]
    fn resolve_render_dimensions_rejects_invalid_and_oversized_bounds() {
        // Explicit < 2 dimensions must be rejected, not silently coerced to 2.
        assert!(resolve_render_dimensions(64, 64, Some(0), Some(180), 4, 8192, 1 << 28).is_err());
        assert!(resolve_render_dimensions(64, 64, Some(320), Some(1), 4, 8192, 1 << 28).is_err());
        assert!(resolve_render_dimensions(64, 64, Some(0), Some(0), 4, 8192, 1 << 28).is_err());

        // Half-specified dimensions must be rejected.
        assert!(resolve_render_dimensions(64, 64, Some(320), None, 4, 8192, 1 << 28).is_err());
        assert!(resolve_render_dimensions(64, 64, None, Some(180), 4, 8192, 1 << 28).is_err());

        // Exceeding GPU max_texture_dimension_2d must be rejected.
        assert!(
            resolve_render_dimensions(64, 64, Some(8193), Some(180), 4, 8192, 1 << 28).is_err()
        );
        assert!(
            resolve_render_dimensions(64, 64, Some(320), Some(8193), 4, 8192, 1 << 28).is_err()
        );

        // Exceeding GPU max_buffer_size must be rejected.
        assert!(resolve_render_dimensions(64, 64, Some(1024), Some(1024), 16, 8192, 1024).is_err());

        // Overflowing u32 padded_bytes_per_row must be rejected cleanly without wrapping.
        assert!(
            resolve_render_dimensions(64, 64, Some(300_000_000), Some(2), 16, u32::MAX, u64::MAX)
                .is_err()
        );

        // Valid dimensions return exact aligned row and buffer size.
        let (w, h, row, size) =
            resolve_render_dimensions(1920, 1080, Some(320), Some(180), 16, 16384, 1 << 28)
                .expect("valid 320x180");
        assert_eq!((w, h, row, size), (320, 180, 5120, 5120 * 180));
    }

    #[test]
    fn render_project_frame_rejects_invalid_output_dimensions() {
        let project_json = r##"{
            "schemaVersion": "2.1",
            "id": "bounds-check",
            "name": "bounds-check",
            "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##;
        let dir = std::env::temp_dir().join(format!("bridge-bounds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let out = dir.join("out.png");
        let out_str = out.to_string_lossy();

        for dims in [
            (Some(0), Some(180)),
            (Some(320), Some(0)),
            (Some(320), None),
            (None, Some(180)),
            (Some(u32::MAX), Some(180)),
        ] {
            let res =
                render_project_frame_impl(project_json, 0, &out_str, None, false, dims.0, dims.1);
            assert!(res.is_err(), "expected error for output dims {dims:?}");
        }
        assert!(
            !out.exists(),
            "rejected render_project_frame calls must not write output PNG"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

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

        let preview = render_project_frame_impl(
            project_json,
            0,
            &preview_path.to_string_lossy(),
            None,
            false,
            None,
            None,
        )
        .expect("preview frame");
        let exported = render_project_frame_impl(
            project_json,
            0,
            &export_path.to_string_lossy(),
            None,
            true,
            None,
            None,
        )
        .expect("export-mode frame");

        assert_eq!(preview.layers, 1, "preview mode must draw guide layers");
        assert_eq!(
            exported.layers, 0,
            "export mode (require_providers=true) must omit guide layers"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_project_frame_scales_4k_cover_directly_to_320x180_with_zero_leaks() {
        let project_json = r##"{
            "schemaVersion": "2.1",
            "id": "cover-4k",
            "name": "cover-4k",
            "metadata": { "width": 3840, "height": 2160, "fps": 30, "backgroundColor": "#000000" },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{
                    "id": "hero-rect",
                    "type": "shape",
                    "shapeType": "rectangle",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "fillColor": "#ff0000",
                    "transform": { "x": 0, "y": 0, "width": 3840, "height": 2160 }
                }],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        }"##;
        let dir = std::env::temp_dir().join(format!("bridge-cover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let cover_path = dir.join("cover.png");

        let rendered = render_project_frame_impl(
            project_json,
            0,
            &cover_path.to_string_lossy(),
            None,
            false,
            Some(320),
            Some(180),
        )
        .expect("320x180 cover render");

        assert_eq!((rendered.width, rendered.height), (320, 180));
        assert_eq!(rendered.layers, 1);
        let (rgba, (w, h)) = editor_media::picture::read_picture(&cover_path).expect("read png");
        assert_eq!((w, h), (320, 180));
        let center = ((h / 2) * w + (w / 2)) as usize * 4;
        assert!(
            rgba[center] > 240,
            "expected red channel > 240, got {}",
            rgba[center]
        );
        assert!(
            rgba[center + 1] < 15,
            "expected green channel < 15, got {}",
            rgba[center + 1]
        );
        assert!(
            rgba[center + 2] < 15,
            "expected blue channel < 15, got {}",
            rgba[center + 2]
        );

        let counts = crate::engine_counts();
        assert_eq!((counts.threads, counts.decoders, counts.leases), (0, 0, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
