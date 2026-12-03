//! The size 0.1.11's preview renders at (`features/preview/utils/preview-render-size.ts`'s `getRealtimePreviewRenderSize`,
//! then `studio/preview/quality.ts`'s `scalePreviewRenderSize`, as `usePreviewCompositionModel` chains them): a project
//! of at most 1920 × 1080 pixels renders whole; a larger one at the player's size in device pixels or the pixel budget,
//! whichever is smaller, its width rounded up to 32 pixels; then the preview quality (full, a half, a third, a quarter)
//! scales that, both sides even. The project's own size stays the scene's logical space: the preview draws it scaled
//! (`canvas-render-scale.ts`). Held to 0.1.11's own functions by `tests/preview_size_oracle.rs`.

/// The pixel budget of a preview rendered in real time.
pub const MAX_REALTIME_PREVIEW_PIXELS: f64 = 1920.0 * 1080.0;
/// The width step a reduced preview's width is rounded up to.
const PREVIEW_WIDTH_BUCKET_PX: f64 = 32.0;

/// `Math.max(2, Math.round(v))`, then the next even number.
fn even(value: f64) -> u32 {
    let rounded = value.round().max(2.0) as u32;
    if rounded.is_multiple_of(2) {
        rounded
    } else {
        rounded + 1
    }
}

/// `getRealtimePreviewRenderSize`: the preview's size at full quality for a project of `project` pixels shown in a
/// player of `player` CSS pixels at `device_pixel_ratio`.
pub fn realtime_render_size(
    project: (f64, f64),
    player: (f64, f64),
    device_pixel_ratio: f64,
) -> (u32, u32) {
    let width = project.0.round().max(2.0);
    let height = project.1.round().max(2.0);
    let pixels = width * height;
    if pixels <= MAX_REALTIME_PREVIEW_PIXELS {
        return (width as u32, height as u32);
    }
    let visible_width = (player.0 * device_pixel_ratio).max(2.0);
    let visible_height = (player.1 * device_pixel_ratio).max(2.0);
    let visible_scale = (visible_width / width)
        .max(visible_height / height)
        .min(1.0);
    let budget_scale = (MAX_REALTIME_PREVIEW_PIXELS / pixels).sqrt().min(1.0);
    let scale = visible_scale.min(budget_scale);
    let bucketed =
        width.min(((width * scale) / PREVIEW_WIDTH_BUCKET_PX).ceil() * PREVIEW_WIDTH_BUCKET_PX);
    let w = even(bucketed);
    (w, even((f64::from(w) / width) * height))
}

/// `scalePreviewRenderSize`: `size` at the preview quality `quality` (a quality outside (0, 1) leaves it).
pub fn scale_for_quality(size: (u32, u32), quality: f64) -> (u32, u32) {
    if !(quality > 0.0 && quality < 1.0) {
        return size;
    }
    let width = even(f64::from(size.0) * quality);
    (
        width,
        even((f64::from(width) / f64::from(size.0)) * f64::from(size.1)),
    )
}

/// The size the preview renders at: [`realtime_render_size`], then [`scale_for_quality`].
pub fn preview_render_size(
    project: (f64, f64),
    player: (f64, f64),
    device_pixel_ratio: f64,
    quality: f64,
) -> (u32, u32) {
    scale_for_quality(
        realtime_render_size(project, player, device_pixel_ratio),
        quality,
    )
}

/// Preview render size capped to the player's actual backing pixel dimensions (and to `project` /
/// `MAX_REALTIME_PREVIEW_PIXELS`), bucketed to `PREVIEW_WIDTH_BUCKET_PX` with even dimensions, then scaled by `quality`.
pub fn viewport_preview_render_size(
    project: (f64, f64),
    player: (f64, f64),
    device_pixel_ratio: f64,
    quality: f64,
) -> (u32, u32) {
    let width = project.0.round().max(2.0);
    let height = project.1.round().max(2.0);
    let pixels = width * height;
    let dpr = if device_pixel_ratio.is_finite() && device_pixel_ratio > 0.0 {
        device_pixel_ratio
    } else {
        1.0
    };
    let visible_scale =
        if !player.0.is_finite() || !player.1.is_finite() || player.0 <= 0.0 || player.1 <= 0.0 {
            1.0
        } else {
            let visible_width = (player.0 * dpr).max(2.0);
            let visible_height = (player.1 * dpr).max(2.0);
            (visible_width / width)
                .max(visible_height / height)
                .min(1.0)
        };
    let budget_scale = (MAX_REALTIME_PREVIEW_PIXELS / pixels).sqrt().min(1.0);
    let scale = visible_scale.min(budget_scale);
    let base = if scale >= 1.0 {
        (even(width), even(height))
    } else {
        let bucketed =
            width.min(((width * scale) / PREVIEW_WIDTH_BUCKET_PX).ceil() * PREVIEW_WIDTH_BUCKET_PX);
        let w = even(bucketed);
        (w, even((f64::from(w) / width) * height))
    };
    scale_for_quality(base, quality)
}

#[cfg(test)]
mod tests {
    use super::viewport_preview_render_size;

    #[test]
    fn viewport_preview_render_size_caps_to_player_backing_pixels() {
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (477.0, 848.0), 1.0, 1.0),
            (480, 854)
        );
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (477.0, 848.0), 2.0, 1.0),
            (960, 1708)
        );
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (1200.0, 2133.0), 1.0, 1.0),
            (1080, 1920)
        );
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (477.0, 848.0), 1.0, 0.5),
            (240, 428)
        );
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (0.0, 0.0), 1.0, 1.0),
            (1080, 1920)
        );
        assert_eq!(
            viewport_preview_render_size((1080.0, 1920.0), (f64::NAN, 848.0), 1.0, 1.0),
            (1080, 1920)
        );
    }
}
