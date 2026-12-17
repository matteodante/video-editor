//! How the whole picture moves between two pictures, from patches followed one by one.

use crate::tracker::{GrayFrame, GrayPyramid, klt_track_point};
use editor_core::track::PointTrackConfig;

/// Patches looked for across and down: one per cell, where the cell has the most texture.
const CELLS: (usize, usize) = (12, 9);
/// Least texture a patch needs to be followed (the smaller eigenvalue of its gradient matrix, per pixel).
const MIN_TEXTURE: f64 = 2e-5;
/// Least likeness between a patch and where it was found (0.5 is no likeness, 1 the same patch).
const MIN_CONFIDENCE: f64 = 0.85;
/// Fewest patches that say something about the whole picture.
pub const MIN_PATCHES: usize = 8;

/// A picture ready to be compared with another.
pub struct Tracked {
    pyramid: GrayPyramid,
}

/// How the picture moved from one to the other. Lengths are shares of the picture's width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flow {
    /// The median length of the patches' paths. Not the length of one common shift: flying forward or rolling moves
    /// every patch while the picture as a whole goes nowhere.
    pub typical: f64,
    /// Nine patches in ten moved less than this.
    pub most: f64,
    /// The median path.
    pub shift: [f64; 2],
    /// How much the picture opens up, as it does flying into it: the outward path at its left and right edges.
    pub opening: f64,
    /// The share of the textured patches that were found again.
    pub followed: f64,
    /// Textured patches looked for.
    pub patches: usize,
    /// The mean change in luma, 0 to 1, on pictures so small that noise averages out of them.
    pub change: f64,
}

impl Flow {
    /// Whether enough of the picture was found again to trust the rest.
    pub fn is_sure(&self) -> bool {
        self.patches >= MIN_PATCHES && self.followed >= 0.5
    }
}

impl Tracked {
    pub fn new(luma: &GrayFrame) -> Self {
        let mut pyramid = GrayPyramid::build(luma.clone(), 4);
        // Patches are followed on the half-size picture: four times less work, and less noise to follow.
        if pyramid.levels.len() > 2 {
            pyramid.levels.remove(0);
        }
        Self { pyramid }
    }

    pub fn flow_to(&self, next: &Self) -> Flow {
        let base = &self.pyramid.levels[0];
        let width = f64::from(base.width);
        let config = PointTrackConfig {
            pattern_radius: 5,
            search_radius: base.width / 6,
            max_iterations: 12,
            ..PointTrackConfig::default()
        };
        let corners = textured_patches(base);
        let paths: Vec<([f64; 2], [f64; 2])> = corners
            .iter()
            .filter_map(|&from| {
                let (to, confidence) =
                    klt_track_point(&self.pyramid, &next.pyramid, from, from, &config);
                (confidence >= MIN_CONFIDENCE).then(|| {
                    let centre = [
                        from[0] / width - 0.5,
                        (from[1] - f64::from(base.height) / 2.0) / width,
                    ];
                    (
                        centre,
                        [(to[0] - from[0]) / width, (to[1] - from[1]) / width],
                    )
                })
            })
            .collect();
        let mut flow = Flow {
            patches: corners.len(),
            followed: paths.len() as f64 / corners.len().max(1) as f64,
            change: self.change_to(next),
            ..Flow::default()
        };
        if paths.is_empty() {
            return flow;
        }
        let mut lengths: Vec<f64> = paths.iter().map(|(_, by)| by[0].hypot(by[1])).collect();
        flow.typical = quantile(&mut lengths, 0.5);
        flow.most = quantile(&mut lengths, 0.9);
        flow.shift = [0, 1].map(|axis| {
            quantile(
                &mut paths.iter().map(|(_, by)| by[axis]).collect::<Vec<_>>(),
                0.5,
            )
        });
        let (mut outward, mut reach) = (0.0, 0.0);
        for (at, by) in &paths {
            outward += at[0] * (by[0] - flow.shift[0]) + at[1] * (by[1] - flow.shift[1]);
            reach += at[0] * at[0] + at[1] * at[1];
        }
        flow.opening = outward / reach.max(1e-9) * 0.5;
        flow
    }

    fn change_to(&self, next: &Self) -> f64 {
        let (Some(a), Some(b)) = (self.pyramid.levels.last(), next.pyramid.levels.last()) else {
            return 0.0;
        };
        let total: f64 = a
            .data
            .iter()
            .zip(&b.data)
            .map(|(a, b)| f64::from((a - b).abs()))
            .sum();
        total / a.data.len().max(1) as f64
    }
}

/// The value `share` of the way up the sorted `values` (0 when there are none).
pub fn quantile(values: &mut [f64], share: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * share).round() as usize]
}

fn textured_patches(frame: &GrayFrame) -> Vec<[f64; 2]> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    const MARGIN: usize = 6;
    if w <= 2 * MARGIN + 2 || h <= 2 * MARGIN + 2 {
        return Vec::new();
    }
    let gradient = |x: usize, y: usize| {
        let at = |x: usize, y: usize| f64::from(frame.data[y * w + x]);
        (
            0.5 * (at(x + 1, y) - at(x - 1, y)),
            0.5 * (at(x, y + 1) - at(x, y - 1)),
        )
    };
    let texture = |cx: usize, cy: usize| {
        let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
        for y in cy - 3..=cy + 3 {
            for x in cx - 3..=cx + 3 {
                let (gx, gy) = gradient(x, y);
                xx += gx * gx;
                xy += gx * gy;
                yy += gy * gy;
            }
        }
        let half = (xx + yy) / 2.0;
        (half - (((xx - yy) / 2.0).powi(2) + xy * xy).sqrt()) / 49.0
    };
    let (cell_w, cell_h) = (
        (w - 2 * MARGIN) as f64 / CELLS.0 as f64,
        (h - 2 * MARGIN) as f64 / CELLS.1 as f64,
    );
    let mut patches = Vec::with_capacity(CELLS.0 * CELLS.1);
    for row in 0..CELLS.1 {
        for column in 0..CELLS.0 {
            let range = |index: usize, cell: f64| {
                let from = MARGIN + (index as f64 * cell) as usize;
                from..(MARGIN + ((index + 1) as f64 * cell) as usize).max(from + 1)
            };
            let best = range(row, cell_h)
                .step_by(2)
                .flat_map(|y| range(column, cell_w).step_by(2).map(move |x| (x, y)))
                .map(|(x, y)| (texture(x, y), x, y))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((strength, x, y)) = best
                && strength >= MIN_TEXTURE
            {
                patches.push([x as f64, y as f64]);
            }
        }
    }
    patches
}
