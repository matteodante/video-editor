//! Self-contained 2x2 and 3x3 GPU multicam grid compositor over the keyed `multicam` stream.
//!
//! Composites 1..=4 camera angle pictures into a 2x2 grid or 1..=9 angles into a 3x3 grid
//! directly through `editor_gpu::compositing::Compositor` and `TexturePool` (zero raw
//! `.create_texture(` allocations in frame loops), with aspect-preserving letterbox/pillarbox
//! placement, active-angle tally highlight border, and normalized click hit-testing.

use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::pool::PooledTexture;
use editor_types::compose::MaskSet;
use serde::{Deserialize, Serialize};

/// Keyed viewport stream identifier for live multicam grid monitoring.
pub const MULTICAM_STREAM_KEY: &str = "multicam";

/// Supported live multicam monitor grid layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MulticamGridLayout {
    #[default]
    #[serde(rename = "2x2")]
    Grid2x2,
    #[serde(rename = "3x3")]
    Grid3x3,
}

impl MulticamGridLayout {
    /// Picks the compact layout that fits `angle_count` angles (`<= 4` -> 2x2, else 3x3).
    pub const fn for_angle_count(angle_count: usize) -> Self {
        if angle_count <= 4 {
            Self::Grid2x2
        } else {
            Self::Grid3x3
        }
    }

    /// Number of columns in the grid.
    pub const fn cols(self) -> usize {
        match self {
            Self::Grid2x2 => 2,
            Self::Grid3x3 => 3,
        }
    }

    /// Number of rows in the grid.
    pub const fn rows(self) -> usize {
        match self {
            Self::Grid2x2 => 2,
            Self::Grid3x3 => 3,
        }
    }

    /// Maximum number of camera cells in this grid layout.
    pub const fn capacity(self) -> usize {
        self.cols() * self.rows()
    }

    /// Parses `"2x2"` or `"3x3"` into a [`MulticamGridLayout`].
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "2x2" | "grid2x2" | "Grid2x2" => Some(Self::Grid2x2),
            "3x3" | "grid3x3" | "Grid3x3" => Some(Self::Grid3x3),
            _ => None,
        }
    }
}

/// Configuration for compositing a multicam grid frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamGridSpec {
    pub layout: MulticamGridLayout,
    pub canvas_size: (u32, u32),
    /// Zero-based index of the currently live/program camera angle (`0..layout.capacity()`).
    pub active_angle: usize,
    /// Spacing in canvas pixels between grid cells.
    pub gutter_px: f32,
    /// Tally highlight border thickness in canvas pixels around the active angle cell.
    pub border_px: f32,
    /// Canvas background color `[R, G, B]`.
    pub background: [u8; 3],
    /// Broadcast tally highlight color `[R, G, B]` for the active angle cell.
    pub active_border_color: [u8; 3],
    /// Subtle frame border color `[R, G, B]` for inactive cells.
    pub inactive_border_color: [u8; 3],
}

impl MulticamGridSpec {
    pub fn new(layout: MulticamGridLayout, canvas_size: (u32, u32), active_angle: usize) -> Self {
        Self {
            layout,
            canvas_size,
            active_angle,
            gutter_px: 4.0,
            border_px: 3.0,
            background: [12, 14, 18],
            active_border_color: [239, 68, 68],
            inactive_border_color: [45, 52, 64],
        }
    }
}

/// Computed canvas geometry and tally metadata for one cell of the multicam grid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamGridCell {
    pub angle_index: usize,
    pub row: usize,
    pub col: usize,
    /// Outer cell bounds `[x, y, width, height]` in canvas pixels (including border).
    pub outer_rect: [f32; 4],
    /// Aspect-preserving video draw bounds `[x, y, width, height]` in canvas pixels.
    pub content_rect: [f32; 4],
    pub is_active: bool,
    pub border_color: [u8; 4],
}

/// A decoded/rendered GPU picture for one camera angle ready to composite into the grid.
pub struct MulticamAngleFrame<'a> {
    pub angle_index: usize,
    pub picture: &'a Picture,
    pub source_size: (u32, u32),
}

/// Computes an aspect-preserving letterboxed/pillarboxed `[x, y, width, height]` rectangle
/// centered inside `bounds`.
pub fn fit_rect_preserving_aspect(bounds: [f32; 4], source_size: (u32, u32)) -> [f32; 4] {
    let [bx, by, bw, bh] = bounds;
    if bw <= 0.0 || bh <= 0.0 || source_size.0 == 0 || source_size.1 == 0 {
        return [bx, by, bw.max(0.0), bh.max(0.0)];
    }
    let src_aspect = (source_size.0 as f32) / (source_size.1 as f32);
    let dst_aspect = bw / bh;
    if (src_aspect - dst_aspect).abs() < 1e-4 {
        return [bx, by, bw, bh];
    }
    if src_aspect > dst_aspect {
        let h = bw / src_aspect;
        let y = by + 0.5 * (bh - h);
        [bx, y, bw, h]
    } else {
        let w = bh * src_aspect;
        let x = bx + 0.5 * (bw - w);
        [x, by, w, bh]
    }
}

/// Computes cell geometry and active-angle tally metadata for all cells in `spec.layout`.
///
/// `angle_sizes` maps `angle_index -> Option<(width, height)>` for aspect-preserving fitting.
pub fn compute_grid_cells(
    spec: &MulticamGridSpec,
    angle_sizes: &[Option<(u32, u32)>],
) -> Vec<MulticamGridCell> {
    let cols = spec.layout.cols();
    let rows = spec.layout.rows();
    let canvas_w = (spec.canvas_size.0.max(1)) as f32;
    let canvas_h = (spec.canvas_size.1.max(1)) as f32;
    let gutter = spec.gutter_px.max(0.0);
    let border = spec.border_px.max(0.0);

    let total_gutter_x = gutter * ((cols.saturating_sub(1)) as f32);
    let total_gutter_y = gutter * ((rows.saturating_sub(1)) as f32);
    let cell_w = ((canvas_w - total_gutter_x) / (cols as f32)).max(1.0);
    let cell_h = ((canvas_h - total_gutter_y) / (rows as f32)).max(1.0);

    let mut cells = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            let angle_index = row * cols + col;
            let x = (col as f32) * (cell_w + gutter);
            let y = (row as f32) * (cell_h + gutter);
            let outer_rect = [x, y, cell_w, cell_h];
            let inset = border.min(0.25 * cell_w.min(cell_h));
            let inner_bounds = [
                x + inset,
                y + inset,
                (cell_w - 2.0 * inset).max(1.0),
                (cell_h - 2.0 * inset).max(1.0),
            ];
            let content_rect = match angle_sizes.get(angle_index).copied().flatten() {
                Some(src_size) => fit_rect_preserving_aspect(inner_bounds, src_size),
                None => inner_bounds,
            };
            let is_active = angle_index == spec.active_angle;
            let rgb = if is_active {
                spec.active_border_color
            } else {
                spec.inactive_border_color
            };
            cells.push(MulticamGridCell {
                angle_index,
                row,
                col,
                outer_rect,
                content_rect,
                is_active,
                border_color: [rgb[0], rgb[1], rgb[2], 255],
            });
        }
    }
    cells
}

/// Maps a normalized viewport pointer coordinate `(nx, ny)` in `[0.0, 1.0)` to the corresponding
/// zero-based camera angle index in `layout`.
pub fn angle_at_normalized_point(layout: MulticamGridLayout, nx: f32, ny: f32) -> Option<usize> {
    if !nx.is_finite() || !ny.is_finite() || !(0.0..1.0).contains(&nx) || !(0.0..1.0).contains(&ny)
    {
        return None;
    }
    let cols = layout.cols();
    let rows = layout.rows();
    let col = ((nx * (cols as f32)).floor() as usize).min(cols - 1);
    let row = ((ny * (rows as f32)).floor() as usize).min(rows - 1);
    Some(row * cols + col)
}

/// Maps a canvas pixel coordinate `(x, y)` to the camera angle index in `spec`.
pub fn angle_at_canvas_point(spec: &MulticamGridSpec, x: f32, y: f32) -> Option<usize> {
    if spec.canvas_size.0 == 0 || spec.canvas_size.1 == 0 {
        return None;
    }
    let nx = x / (spec.canvas_size.0 as f32);
    let ny = y / (spec.canvas_size.1 as f32);
    angle_at_normalized_point(spec.layout, nx, ny)
}

/// Builds an axis-aligned [`LayerPlacement`] that draws a picture into `rect = [x, y, w, h]`.
pub fn placement_for_rect(rect: [f32; 4]) -> LayerPlacement {
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: rect,
        viewport: rect,
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: MaskSet::default(),
    }
}

fn pooled_solid_swatch(
    compositor: &Compositor,
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    rgba: [u8; 4],
) -> Picture {
    let tex = compositor.pool().take(
        device,
        label,
        (1, 1),
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    // Clear via render pass on `encoder` (never `queue.write_texture`) so two multicam draws
    // sharing one unsubmitted command buffer cannot overwrite each other's recycled 1x1 swatch.
    let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: tex.view(),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color {
                    r: f64::from(rgba[0]) / 255.0,
                    g: f64::from(rgba[1]) / 255.0,
                    b: f64::from(rgba[2]) / 255.0,
                    a: f64::from(rgba[3]) / 255.0,
                }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        ..Default::default()
    });
    Picture::from_pooled(tex)
}

/// Composites `frames` into a caller-provided GPU `target` texture according to `spec`,
/// drawing tally borders and aspect-preserving camera cells via [`Compositor`].
///
/// Uses `compositor.pool()` for all intermediate swatch textures (zero direct `.create_texture(` calls).
pub fn render_multicam_grid_into(
    device: &wgpu::Device,
    _queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    compositor: &Compositor,
    target: &wgpu::Texture,
    spec: &MulticamGridSpec,
    frames: &[MulticamAngleFrame<'_>],
) -> Vec<MulticamGridCell> {
    let cap = spec.layout.capacity();
    let mut angle_sizes: Vec<Option<(u32, u32)>> = vec![None; cap];
    let mut angle_pics: Vec<Option<&Picture>> = vec![None; cap];
    for frame in frames {
        if frame.angle_index < cap {
            angle_sizes[frame.angle_index] = Some(frame.source_size);
            angle_pics[frame.angle_index] = Some(frame.picture);
        }
    }

    let cells = compute_grid_cells(spec, &angle_sizes);

    let active_swatch = (spec.border_px > 0.0).then(|| {
        pooled_solid_swatch(
            compositor,
            device,
            encoder,
            "multicam active tally",
            [
                spec.active_border_color[0],
                spec.active_border_color[1],
                spec.active_border_color[2],
                255,
            ],
        )
    });
    let inactive_swatch = (spec.border_px > 0.0).then(|| {
        pooled_solid_swatch(
            compositor,
            device,
            encoder,
            "multicam cell frame",
            [
                spec.inactive_border_color[0],
                spec.inactive_border_color[1],
                spec.inactive_border_color[2],
                255,
            ],
        )
    });

    let mut layers: Vec<(LayerPlacement, &Picture)> = Vec::with_capacity(cells.len() * 2);
    for cell in &cells {
        if cell.is_active {
            if let Some(ref swatch) = active_swatch {
                layers.push((placement_for_rect(cell.outer_rect), swatch));
            }
        } else if angle_pics[cell.angle_index].is_some()
            && let Some(ref swatch) = inactive_swatch
        {
            layers.push((placement_for_rect(cell.outer_rect), swatch));
        }

        if let Some(pic) = angle_pics[cell.angle_index] {
            layers.push((placement_for_rect(cell.content_rect), pic));
        }
    }

    compositor.encode(device, encoder, target, spec.background, &layers);
    cells
}

/// Allocates a pooled render target from `compositor.pool()` and renders the multicam grid into it.
pub fn render_multicam_grid_pooled(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    compositor: &Compositor,
    format: wgpu::TextureFormat,
    spec: &MulticamGridSpec,
    frames: &[MulticamAngleFrame<'_>],
) -> (PooledTexture, Vec<MulticamGridCell>) {
    let target = compositor.pool().take(
        device,
        "multicam grid target",
        (spec.canvas_size.0.max(1), spec.canvas_size.1.max(1)),
        format,
        wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
    );
    let cells = render_multicam_grid_into(
        device,
        queue,
        encoder,
        compositor,
        target.texture(),
        spec,
        frames,
    );
    (target, cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_hit_test_maps_all_2x2_and_3x3_cells() {
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, 0.25, 0.25),
            Some(0)
        );
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, 0.75, 0.25),
            Some(1)
        );
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, 0.25, 0.75),
            Some(2)
        );
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, 0.75, 0.75),
            Some(3)
        );
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, -0.01, 0.5),
            None
        );
        assert_eq!(
            angle_at_normalized_point(MulticamGridLayout::Grid2x2, 1.0, 0.5),
            None
        );

        for row in 0..3 {
            for col in 0..3 {
                let nx = (col as f32 + 0.5) / 3.0;
                let ny = (row as f32 + 0.5) / 3.0;
                assert_eq!(
                    angle_at_normalized_point(MulticamGridLayout::Grid3x3, nx, ny),
                    Some(row * 3 + col)
                );
            }
        }
    }

    #[test]
    fn letterbox_fit_preserves_aspect_ratio() {
        // 16:9 inside a square 100x100 cell -> width=100, height=56.25, centered at y=21.875.
        let fitted = fit_rect_preserving_aspect([0.0, 0.0, 100.0, 100.0], (1920, 1080));
        assert!((fitted[0] - 0.0).abs() < 1e-3);
        assert!((fitted[2] - 100.0).abs() < 1e-3);
        assert!((fitted[3] - 56.25).abs() < 1e-3);
        assert!((fitted[1] - 21.875).abs() < 1e-3);
    }
}
