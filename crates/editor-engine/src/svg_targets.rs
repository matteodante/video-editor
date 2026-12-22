//! Computes the rasterization target resolution needed for SVG image layers in a project so
//! scaled-up vector assets stay crisp in preview, single-frame renders, and export up to
//! [`editor_media::svg::MAX_SVG_DIM`].

use editor_core::project::{Content, Layer, MediaFit, Project, Timeline};
use editor_core::transforms::covered_rect;
use editor_media::svg::MAX_SVG_DIM;
use editor_types::property::{PropertyId, PropertyValue};
use std::collections::HashMap;
use std::path::Path;

fn max_keyframe_scalar(tl: &Timeline, item_id: &str, prop: PropertyId) -> Option<f64> {
    let kf = tl.keyframes(item_id)?;
    let lane = kf.lane(&prop);
    lane.iter()
        .filter_map(|k| match k.value {
            PropertyValue::Scalar(v) => Some(v),
            _ => None,
        })
        .filter(|v| v.is_finite() && *v > 0.0)
        .reduce(f64::max)
}

fn layer_needed_size(
    tl: &Timeline,
    layer: &Layer,
    canvas: (f64, f64),
    scale_x: f64,
    scale_y: f64,
) -> (u32, u32) {
    let base_w = layer
        .live
        .as_ref()
        .and_then(|l| l.width)
        .or_else(|| layer.transform.and_then(|t| t.width))
        .unwrap_or(canvas.0)
        .max(1.0);
    let base_h = layer
        .live
        .as_ref()
        .and_then(|l| l.height)
        .or_else(|| layer.transform.and_then(|t| t.height))
        .unwrap_or(canvas.1)
        .max(1.0);

    let max_w =
        max_keyframe_scalar(tl, &layer.id, PropertyId::Width).map_or(base_w, |v| base_w.max(v));
    let max_h =
        max_keyframe_scalar(tl, &layer.id, PropertyId::Height).map_or(base_h, |v| base_h.max(v));

    let sx3d = if layer.transform_3d.is_3d {
        (layer.transform_3d.scale[0] / 100.0).abs().max(1.0)
    } else {
        1.0
    };
    let sy3d = if layer.transform_3d.is_3d {
        (layer.transform_3d.scale[1] / 100.0).abs().max(1.0)
    } else {
        1.0
    };

    let (target_w, target_h) = if layer.media_fit() == Some(MediaFit::Cover)
        && let Some((sw, sh)) = layer.source_size
    {
        let covered = covered_rect(sw, sh, max_w, max_h);
        (covered.width, covered.height)
    } else {
        (max_w, max_h)
    };
    let w = ((target_w * sx3d * scale_x).ceil() as u32).clamp(1, MAX_SVG_DIM);
    let h = ((target_h * sy3d * scale_y).ceil() as u32).clamp(1, MAX_SVG_DIM);
    (w, h)
}

fn collect_timeline(
    tl: &Timeline,
    canvas: (f64, f64),
    scale_x: f64,
    scale_y: f64,
    out: &mut HashMap<String, (u32, u32)>,
) {
    for layer in tl.layers() {
        let Content::Image { media_id, .. } = &layer.content else {
            continue;
        };
        let (w, h) = layer_needed_size(tl, layer, canvas, scale_x, scale_y);
        out.entry(media_id.clone())
            .and_modify(|prev| {
                prev.0 = prev.0.max(w);
                prev.1 = prev.1.max(h);
            })
            .or_insert((w, h));
    }
}

/// Computes the maximum pixel dimensions `(w, h)` needed per `Content::Image` `media_id`
/// across the root timeline and all nested compositions, scaled to `output_size` if given.
pub fn project_svg_target_sizes(
    project: &Project,
    output_size: Option<(u32, u32)>,
) -> HashMap<String, (u32, u32)> {
    let pw = f64::from(project.width.max(1));
    let ph = f64::from(project.height.max(1));
    let (scale_x, scale_y) = match output_size {
        Some((ow, oh)) => (f64::from(ow.max(1)) / pw, f64::from(oh.max(1)) / ph),
        None => (1.0, 1.0),
    };
    let mut out = HashMap::new();
    collect_timeline(&project.timeline, (pw, ph), scale_x, scale_y, &mut out);
    for comp in project.compositions.values() {
        let cw = comp.width.max(1.0);
        let ch = comp.height.max(1.0);
        collect_timeline(
            &comp.timeline,
            (cw, ch),
            scale_x.max(1.0),
            scale_y.max(1.0),
            &mut out,
        );
    }
    out
}

/// Loads a still picture for `media_id` at the resolution needed by the project (for SVGs,
/// rasterizing up to [`MAX_SVG_DIM`] so scaled-up layers stay sharp).
pub fn read_project_picture(
    targets: &HashMap<String, (u32, u32)>,
    media_id: &str,
    file: &Path,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    editor_media::picture::read_picture_for_target(file, targets.get(media_id).copied())
}
