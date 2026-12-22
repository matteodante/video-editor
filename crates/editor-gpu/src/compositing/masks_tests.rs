use super::*;
use crate::device::Gpu;
use editor_types::compose::MAX_MASKS;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One LSB of an 8-bit alpha.
const LSB: f64 = 1.0 / 255.0;

fn polygon(points: &[[f32; 2]]) -> Vec<[f32; 4]> {
    (0..points.len())
        .map(|k| {
            let (a, b) = (points[k], points[(k + 1) % points.len()]);
            [a[0], a[1], b[0], b[1]]
        })
        .collect()
}

fn ellipse(c: [f32; 2], r: [f32; 2], n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|k| {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()]
        })
        .collect()
}

fn star(c: [f32; 2], outer: f32, inner: f32, points: usize) -> Vec<[f32; 2]> {
    (0..points * 2)
        .map(|k| {
            let a = k as f32 / (points * 2) as f32 * std::f32::consts::TAU - 1.3;
            let r = if k % 2 == 0 { outer } else { inner };
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

fn turned_square(c: [f32; 2], half: f32, degrees: f32) -> Vec<[f32; 2]> {
    let (s, co) = degrees.to_radians().sin_cos();
    [[-half, -half], [half, -half], [half, half], [-half, half]]
        .map(|[x, y]| [c[0] + x * co - y * s, c[1] + x * s + y * co])
        .to_vec()
}

/// A stack of `masks` (each its outline and its shape's settings), top first.
fn set(masks: &[(Vec<[f32; 4]>, MaskShape)]) -> MaskSet {
    let mut set = MaskSet {
        masks: [MaskShape::default(); MAX_MASKS],
        count: masks.len() as u32,
        segments: Vec::new(),
    };
    for (k, (outline, shape)) in masks.iter().enumerate() {
        let first = set.segments.len() as u32;
        set.segments.extend(outline);
        set.masks[k] = MaskShape {
            outline: [first, outline.len() as u32],
            ..*shape
        };
    }
    set
}

fn filled(mode: MaskBooleanMode) -> MaskShape {
    MaskShape {
        coverage: MaskCoverage::FillOutline,
        opacity: 1.0,
        mode,
        ..Default::default()
    }
}

fn half(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f64::from(h & 0x3ff);
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 => f64::INFINITY,
        _ => (1.0 + frac / 1024.0) * 2f64.powi(exp - 15),
    }
}

struct Rig {
    gpu: Gpu,
    raster: MaskRaster,
    pool: TexturePool,
    errors: Arc<AtomicUsize>,
}

impl Rig {
    fn new() -> Self {
        let gpu = Gpu::new(true).expect("GPU");
        let errors = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&errors);
        gpu.device.on_uncaptured_error(Arc::new(move |e| {
            eprintln!("wgpu error: {e}");
            count.fetch_add(1, Ordering::Relaxed);
        }));
        let raster = MaskRaster::new(&gpu.device);
        Self {
            gpu,
            raster,
            pool: TexturePool::default(),
            errors,
        }
    }

    fn draw(&self, set: &MaskSet, (w, h): (u32, u32)) -> Vec<f64> {
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        let picture = self
            .raster
            .encode(device, &mut encoder, &self.pool, set, (w, h))
            .expect("rasterized masks");
        let row = (w * 2).div_ceil(256) * 256;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mask readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            picture.texture().expect("pooled").as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        let bytes = slice.get_mapped_range().expect("range").to_vec();
        assert_eq!(self.errors.load(Ordering::Relaxed), 0, "wgpu errors");
        (0..h)
            .flat_map(|y| {
                let bytes = &bytes;
                (0..w).map(move |x| {
                    let at = (y * row + x * 2) as usize;
                    half(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
                })
            })
            .collect()
    }

    /// The largest difference between the GPU's coverage of `set` and the oracle's, which must be under one LSB.
    fn holds(&self, set: &MaskSet, size: (u32, u32), what: &str) -> Vec<f64> {
        let gpu = self.draw(set, size);
        let cpu = oracle::coverage(set, size);
        let (worst, at) = gpu
            .iter()
            .zip(&cpu)
            .enumerate()
            .map(|(i, (g, c))| ((g - c).abs(), i))
            .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
        println!("{what}: worst {worst:.2e} at {at}");
        assert!(
            worst <= LSB,
            "{what}: the GPU is {worst} from the oracle at pixel ({}, {}) (gpu {}, cpu {})",
            at as u32 % size.0,
            at as u32 / size.0,
            gpu[at],
            cpu[at]
        );
        gpu
    }
}

#[test]
fn a_long_slanted_edge_is_binned_only_into_the_tiles_near_it() {
    // Distance from the piece `s` to the tile box `[l, t, r, b]` (0 when they meet).
    fn to_box(s: &[f32; 4], [l, t, r, b]: [f32; 4]) -> f32 {
        let seg = |p: [f32; 2], s: &[f32; 4]| {
            let (ab, ap) = ([s[2] - s[0], s[3] - s[1]], [p[0] - s[0], p[1] - s[1]]);
            let along =
                ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1])).clamp(0.0, 1.0);
            (ap[0] - ab[0] * along).hypot(ap[1] - ab[1] * along)
        };
        let point = |[x, y]: [f32; 2]| {
            (l - x)
                .max(x - r)
                .max(0.0)
                .hypot((t - y).max(y - b).max(0.0))
        };
        let edges = [[l, t, r, t], [r, t, r, b], [r, b, l, b], [l, b, l, t]];
        let crosses = edges.iter().any(|e| {
            let side = |p: [f32; 2], q: &[f32; 4]| {
                (q[2] - q[0]) * (p[1] - q[1]) - (q[3] - q[1]) * (p[0] - q[0])
            };
            side([s[0], s[1]], e) * side([s[2], s[3]], e) <= 0.0
                && side([e[0], e[1]], s) * side([e[2], e[3]], s) <= 0.0
        });
        if crosses || point([s[0], s[1]]) == 0.0 {
            return 0.0;
        }
        [point([s[0], s[1]]), point([s[2], s[3]])]
            .into_iter()
            .chain([[l, t], [r, t], [r, b], [l, b]].map(|c| seg(c, s)))
            .fold(f32::INFINITY, f32::min)
    }
    let expansion = 12.0;
    let shape = MaskShape {
        expansion,
        ..filled(MaskBooleanMode::Add)
    };
    let set = set(&[(
        polygon(&turned_square([1920.0, 1080.0], 900.0, 20.0)),
        shape,
    )]);
    let prep = Prepared::new(&set, (3840, 2160));
    let across = 3840u32.div_ceil(TILE);
    let reach = expansion + 1.0;
    let mut binned = 0;
    for (k, t) in prep.tiles.iter().enumerate() {
        let (tx, ty) = (
            (k as u32 % across * TILE) as f32,
            (k as u32 / across * TILE) as f32,
        );
        let tile = [tx, ty, tx + TILE as f32, ty + TILE as f32];
        for &piece in &prep.refs[t[0] as usize..(t[0] + t[1]) as usize] {
            let d = to_box(&prep.pieces[piece as usize], tile);
            assert!(d <= 2.0 * reach, "tile {k} holds a piece {d} px away");
            binned += 1;
        }
    }
    // About three tiles per tile row or column each 1800 px edge spans, not its bounding box's thousand.
    assert!(binned < 4 * 3 * 60, "{binned} pieces binned");
}

#[test]
fn the_four_boolean_operators_match_the_cpu_oracle_within_one_lsb() {
    let rig = Rig::new();
    let size = (160, 96);
    let round = polygon(&ellipse([62.0, 48.0], [40.0, 30.0], 48));
    let square = polygon(&turned_square([98.0, 50.0], 28.0, 20.0));
    for first in [MaskBooleanMode::Add, MaskBooleanMode::Subtract] {
        for mode in [
            MaskBooleanMode::Add,
            MaskBooleanMode::Subtract,
            MaskBooleanMode::Intersect,
            MaskBooleanMode::Difference,
        ] {
            let masks = set(&[
                (round.clone(), filled(first)),
                (square.clone(), filled(mode)),
            ]);
            let got = rig.holds(&masks, size, &format!("{first:?} then {mode:?}"));
            // Where only the square covers (its right corner), only Add and Difference show it, from an Add start.
            let only_square = got[(50 * size.0 + 124) as usize];
            let overlap = got[(48 * size.0 + 85) as usize];
            let expect = |add: f64, sub: f64, int: f64, dif: f64| match mode {
                MaskBooleanMode::Add => add,
                MaskBooleanMode::Subtract => sub,
                MaskBooleanMode::Intersect => int,
                MaskBooleanMode::Difference => dif,
            };
            if first == MaskBooleanMode::Add {
                assert_eq!(only_square, expect(1.0, 0.0, 0.0, 1.0), "{mode:?}");
                assert_eq!(overlap, expect(1.0, 0.0, 1.0, 0.0), "{mode:?}");
            }
        }
    }
}

#[test]
fn positive_and_negative_expansion_match_the_cpu_oracle_within_one_lsb() {
    let rig = Rig::new();
    let size = (192, 160);
    let outline = polygon(&star([96.0, 80.0], 56.0, 26.0, 5));
    let mut drawn = Vec::new();
    for expansion in [0.0, 12.0, -12.0, 3.3, -5.7, 40.0] {
        let masks = set(&[(
            outline.clone(),
            MaskShape {
                expansion,
                ..filled(MaskBooleanMode::Add)
            },
        )]);
        drawn.push(rig.holds(&masks, size, &format!("expansion {expansion}")));
    }
    // 10 px outside the tip of the top point: out at 0, in once grown by 12; its centre leaves a star shrunk by
    // 12 only where the arms are under 24 px wide.
    let outside = (80.0 - 56.0 * 1.3f32.sin() - 10.0) as u32 * size.0
        + (96.0 + 56.0 * (-1.3f32).cos()) as u32;
    assert_eq!(drawn[0][outside as usize], 0.0);
    assert_eq!(drawn[1][outside as usize], 1.0);
    assert_eq!(drawn[2][(80 * size.0 + 96) as usize], 1.0);
}

#[test]
fn overlapping_loops_leave_no_seam_and_a_figure_eight_fills_both_lobes() {
    let rig = Rig::new();
    let size = (128, 96);
    // Two loops of one outline, wound the same way, overlapping in x 50..70: their edges inside the overlap
    // have the region on both sides.
    let mut loops = polygon(&[[20.0, 20.0], [70.0, 20.0], [70.0, 76.0], [20.0, 76.0]]);
    loops.extend(polygon(&[
        [50.0, 30.0],
        [108.0, 30.0],
        [108.0, 66.0],
        [50.0, 66.0],
    ]));
    for expansion in [0.0, 6.0, -6.0] {
        let masks = set(&[(
            loops.clone(),
            MaskShape {
                expansion,
                ..filled(MaskBooleanMode::Add)
            },
        )]);
        let got = rig.holds(&masks, size, &format!("loops, expansion {expansion}"));
        for y in [40u32, 48, 56] {
            for x in [50u32, 69] {
                assert_eq!(got[(y * size.0 + x) as usize], 1.0, "a seam at ({x}, {y})");
            }
        }
    }
    // A bow tie crossing itself at (64, 48): one lobe winds +1, the other -1; both fill.
    let bow = polygon(&[[24.0, 16.0], [104.0, 80.0], [104.0, 16.0], [24.0, 80.0]]);
    let got = rig.holds(
        &set(&[(bow, filled(MaskBooleanMode::Add))]),
        size,
        "figure eight",
    );
    assert_eq!(got[(48 * size.0 + 36) as usize], 1.0);
    assert_eq!(got[(48 * size.0 + 92) as usize], 1.0);
    assert_eq!(got[(20 * size.0 + 64) as usize], 0.0);
}

#[test]
fn shapes_overhanging_a_canvas_of_partial_tiles_match_the_cpu_oracle_within_one_lsb() {
    // 150 x 100: the last tile column is 22 px wide and the last tile row 4 px high; both outlines leave the
    // canvas on every side, so pieces are clipped to the tile grid and rows parities start off the canvas.
    let rig = Rig::new();
    let size = (150, 100);
    let spiky = polygon(&star([75.0, 50.0], 95.0, 28.0, 7));
    let round = polygon(&ellipse([90.0, 60.0], [85.0, 52.0], 64));
    for expansion in [7.0, -7.0] {
        let masks = set(&[
            (
                spiky.clone(),
                MaskShape {
                    expansion,
                    ..filled(MaskBooleanMode::Add)
                },
            ),
            (
                round.clone(),
                MaskShape {
                    expansion: -expansion,
                    ..filled(MaskBooleanMode::Difference)
                },
            ),
        ]);
        rig.holds(&masks, size, &format!("overhanging, expansion {expansion}"));
        let feathered = set(&[(
            spiky.clone(),
            MaskShape {
                expansion,
                feather: 2.5,
                ..filled(MaskBooleanMode::Subtract)
            },
        )]);
        rig.holds(
            &feathered,
            size,
            &format!("overhanging, feathered, expansion {expansion}"),
        );
    }
}

#[test]
fn feathered_inverted_and_faded_masks_match_the_cpu_oracle_within_one_lsb() {
    let rig = Rig::new();
    let size = (160, 128);
    let outline = polygon(&star([70.0, 64.0], 50.0, 22.0, 6));
    let square = polygon(&turned_square([110.0, 60.0], 30.0, 0.0));
    let masks = set(&[
        (
            outline.clone(),
            MaskShape {
                feather: 3.0,
                expansion: 5.0,
                ..filled(MaskBooleanMode::Add)
            },
        ),
        (
            square.clone(),
            MaskShape {
                invert: true,
                opacity: 0.6,
                ..filled(MaskBooleanMode::Difference)
            },
        ),
        (
            polygon(&ellipse([40.0, 40.0], [24.0, 18.0], 32)),
            MaskShape {
                feather: 6.0,
                expansion: -4.0,
                ..filled(MaskBooleanMode::Subtract)
            },
        ),
    ]);
    rig.holds(&masks, size, "feathered, inverted, faded");
    // A stack that only multiplies leaves its plain rectangles to the layer pass and rasterizes the rest.
    let rect = MaskShape {
        coverage: MaskCoverage::FillRect,
        rect: [10.0, 10.0, 150.0, 118.0],
        opacity: 1.0,
        ..Default::default()
    };
    let multiplying = set(&[
        (Vec::new(), rect),
        (outline, filled(MaskBooleanMode::Intersect)),
    ]);
    assert!(multiplying.inline(0) && !multiplying.inline(1));
    rig.holds(&multiplying, size, "multiplying, the rectangle inline");
}
