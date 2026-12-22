use super::Scene;
use crate::keyframes::animated_crop;
use crate::project::{Layer, MaskBooleanMode, ProjectError};
use crate::transforms::{Affine, FitMode, media_crop_layout, resolve_crop};
use editor_types::compose::{MAX_MASKS, MaskCoverage, MaskSet, MaskShape};

fn snap_coord(v: f64) -> f32 {
    ((v * 1e9).round() / 1e9) as f32
}

/// Applies static or animated crop to a vector/text layer's transform box
/// `(box_left, box_top, box_w, box_h)`. Returns `Ok(false)` when the layer is
/// completely cropped away.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_box_crop(
    scene: &Scene,
    layer: &Layer,
    relative_frame: f64,
    box_rect: (f64, f64, f64, f64),
    matrix: Option<Affine>,
    clip: &mut [f32; 4],
    feather: &mut [f32; 4],
    masks: &mut MaskSet,
    kind_label: &str,
) -> Result<bool, ProjectError> {
    let crop_dims = (
        layer
            .source_size
            .map(|s| s.0)
            .or(layer.transform.and_then(|t| t.width))
            .unwrap_or(scene.logical.0)
            .max(1.0),
        layer
            .source_size
            .map(|s| s.1)
            .or(layer.transform.and_then(|t| t.height))
            .unwrap_or(scene.logical.1)
            .max(1.0),
    );
    let crop = animated_crop(
        layer.crop.as_ref(),
        scene.timeline.keyframes(&layer.id),
        relative_frame,
        crop_dims,
    );
    let rc = resolve_crop(crop.as_ref());
    if rc == resolve_crop(None) {
        return Ok(true);
    }
    let (box_left, box_top, box_w, box_h) = box_rect;
    let layout = media_crop_layout((box_w, box_h), (box_w, box_h), crop.as_ref(), FitMode::Fill);
    if layout.viewport_rect.width <= 0.0 || layout.viewport_rect.height <= 0.0 {
        return Ok(false);
    }
    let x0 = box_left + layout.viewport_rect.x;
    let y0 = box_top + layout.viewport_rect.y;
    let x1 = x0 + layout.viewport_rect.width;
    let y1 = y0 + layout.viewport_rect.height;
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .map(|(x, y)| matrix.map_or((x, y), |t| t.apply(x, y)));
    let axis_aligned = matrix.is_none_or(|t| {
        (t.b.abs() < 1e-9 && t.c.abs() < 1e-9) || (t.a.abs() < 1e-9 && t.d.abs() < 1e-9)
    });
    let f = layout.feather_pixels;
    if axis_aligned {
        let xs = corners.map(|c| c.0);
        let ys = corners.map(|c| c.1);
        let min_x = snap_coord(xs.iter().copied().fold(f64::MAX, f64::min));
        let min_y = snap_coord(ys.iter().copied().fold(f64::MAX, f64::min));
        let max_x = snap_coord(xs.iter().copied().fold(f64::MIN, f64::max));
        let max_y = snap_coord(ys.iter().copied().fold(f64::MIN, f64::max));
        clip[0] = clip[0].max(min_x);
        clip[1] = clip[1].max(min_y);
        clip[2] = clip[2].min(max_x);
        clip[3] = clip[3].min(max_y);
        if clip[2] <= clip[0] || clip[3] <= clip[1] {
            return Ok(false);
        }
        let t = matrix.unwrap_or(Affine::IDENTITY);
        let mut assign = |dx: f64, dy: f64, val: f64| {
            let v = val as f32;
            if v <= 0.0 {
                return;
            }
            if dx.abs() >= dy.abs() {
                if dx < 0.0 {
                    feather[0] = feather[0].max(v);
                } else {
                    feather[1] = feather[1].max(v);
                }
            } else if dy < 0.0 {
                feather[2] = feather[2].max(v);
            } else {
                feather[3] = feather[3].max(v);
            }
        };
        assign(-t.a, -t.b, f.left);
        assign(t.a, t.b, f.right);
        assign(-t.c, -t.d, f.top);
        assign(t.c, t.d, f.bottom);
    } else {
        if masks.count as usize >= MAX_MASKS {
            return Err(ProjectError(format!(
                "the {kind_label} `{}` is cut by {MAX_MASKS} masks and its cropped box, which v2 does not draw yet",
                layer.id
            )));
        }
        let t = matrix.unwrap_or(Affine::IDENTITY);
        let sx = t.a.hypot(t.b).max(1e-6);
        let sy = t.c.hypot(t.d).max(1e-6);
        let outline_feather = ((f.left.max(f.right) * sx).max(f.top.max(f.bottom) * sy)) as f32;
        // Expand uncropped sides beyond the Gaussian feather support (`ceil(3 * sigma)`)
        // plus layer overhang so crop softness feathers only the cropped side(s).
        let canvas_pad = (3.0 * f64::from(outline_feather)).ceil() + 4.0;
        let pad_x = canvas_pad / sx + box_w.max(32.0);
        let pad_y = canvas_pad / sy + box_h.max(32.0);
        let mx0 = if rc.left > 0.0 { x0 } else { x0 - pad_x };
        let mx1 = if rc.right > 0.0 { x1 } else { x1 + pad_x };
        let my0 = if rc.top > 0.0 { y0 } else { y0 - pad_y };
        let my1 = if rc.bottom > 0.0 { y1 } else { y1 + pad_y };
        let mask_corners = [(mx0, my0), (mx1, my0), (mx1, my1), (mx0, my1)]
            .map(|(x, y)| matrix.map_or((x, y), |m| m.apply(x, y)));
        let first = masks.segments.len();
        for k in 0..4 {
            let (a, b) = (mask_corners[k], mask_corners[(k + 1) % 4]);
            masks
                .segments
                .push([a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32]);
        }
        let xs = mask_corners.map(|c| c.0 as f32);
        let ys = mask_corners.map(|c| c.1 as f32);
        masks.masks[masks.count as usize] = MaskShape {
            coverage: MaskCoverage::Outline,
            rect: [
                xs.iter().copied().fold(f32::MAX, f32::min),
                ys.iter().copied().fold(f32::MAX, f32::min),
                xs.iter().copied().fold(f32::MIN, f32::max),
                ys.iter().copied().fold(f32::MIN, f32::max),
            ],
            outline: [first as u32, 4],
            invert: false,
            opacity: 1.0,
            feather: outline_feather,
            mode: MaskBooleanMode::Intersect,
            expansion: 0.0,
        };
        masks.count += 1;
    }
    Ok(true)
}
