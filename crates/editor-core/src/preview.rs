pub const MAX_REALTIME_PREVIEW_PIXELS: f64 = 1920.0 * 1080.0;
const PREVIEW_WIDTH_BUCKET_PX: f64 = 32.0;

fn even(value: f64) -> u32 {
    let rounded = value.round().max(2.0) as u32;
    if rounded.is_multiple_of(2) {
        rounded
    } else {
        rounded + 1
    }
}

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
