#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowDetail {
    Normal,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowEdges {
    Mix,
    Nearest,
}

const QUARTER_ABOVE_PIXELS: u64 = 2 * 1920 * 1080;
const COARSEST_SIDE: u32 = 32;
pub fn flow_scale_for(frame: FlowSize, detail: FlowDetail) -> u32 {
    let large = frame.width as u64 * frame.height as u64 > QUARTER_ABOVE_PIXELS;
    match detail {
        FlowDetail::High => {
            if large {
                2
            } else {
                1
            }
        }
        FlowDetail::Normal => {
            if large {
                4
            } else {
                2
            }
        }
    }
}

pub fn flow_size_for(frame: FlowSize, detail: FlowDetail) -> FlowSize {
    let scale = flow_scale_for(frame, detail);
    FlowSize {
        width: (frame.width / scale).max(1),
        height: (frame.height / scale).max(1),
    }
}

pub fn flow_levels(finest: FlowSize) -> Vec<FlowSize> {
    let mut levels = vec![finest];
    let mut cur = finest;
    loop {
        if (cur.width.min(cur.height) >> 1) < COARSEST_SIDE {
            break;
        }
        cur = FlowSize {
            width: cur.width >> 1,
            height: cur.height >> 1,
        };
        levels.push(cur);
    }
    levels
}

/// Computes pyramidal resolution levels for 2D/planar feature tracking, bounded by `max_levels`
/// and stopping once halving would drop below half `COARSEST_SIDE` (16 px).
pub fn tracker_pyramid_levels(frame: FlowSize, max_levels: u32) -> Vec<FlowSize> {
    let cap = max_levels.clamp(1, 8) as usize;
    let min_side = (COARSEST_SIDE / 2).max(16);
    let mut levels = Vec::with_capacity(cap);
    let mut cur = FlowSize {
        width: frame.width.max(1),
        height: frame.height.max(1),
    };
    levels.push(cur);
    while levels.len() < cap {
        let next_w = cur.width >> 1;
        let next_h = cur.height >> 1;
        if next_w.min(next_h) < min_side {
            break;
        }
        cur = FlowSize {
            width: next_w,
            height: next_h,
        };
        levels.push(cur);
    }
    levels
}

/// Downsamples a row-major `f32` luma plane by 2x into `dst`, reusing `dst`'s capacity.
pub fn downsample_luma_2x(src: &[f32], src_w: u32, src_h: u32, dst: &mut Vec<f32>) -> FlowSize {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = (sw / 2).max(1);
    let dh = (sh / 2).max(1);
    dst.resize(dw * dh, 0.0);
    if sw < 2 || sh < 2 || src.len() < sw * sh {
        dst.fill(0.0);
        return FlowSize {
            width: dw as u32,
            height: dh as u32,
        };
    }
    for y in 0..dh {
        let r0 = &src[(2 * y) * sw..(2 * y + 1) * sw];
        let r1 = &src[(2 * y + 1) * sw..(2 * y + 2) * sw];
        let out_row = &mut dst[y * dw..(y + 1) * dw];
        for (x, out) in out_row.iter_mut().enumerate() {
            let sx = 2 * x;
            *out = 0.25 * (r0[sx] + r0[sx + 1] + r1[sx] + r1[sx + 1]);
        }
    }
    FlowSize {
        width: dw as u32,
        height: dh as u32,
    }
}

pub fn level_work(level: usize, count: usize) -> (usize, i32) {
    let from_top = count - 1 - level;
    let rounds = if from_top < 3 {
        6
    } else if level >= 2 {
        4
    } else {
        3
    };
    (rounds, if level <= 1 { 2 } else { 3 })
}

pub fn splat_packing_for(flow_pixels: u32) -> (u32, f32, u32) {
    if flow_pixels <= 1 << 21 {
        (21, 4.0, 1023)
    } else if flow_pixels <= 1 << 22 {
        (22, 2.0, 511)
    } else if flow_pixels <= 1 << 23 {
        (23, 1.0, 255)
    } else {
        (24, 0.5, 127)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_levels_follow_0_1_11() {
        let uhd = FlowSize {
            width: 3840,
            height: 2880,
        };
        assert_eq!(flow_scale_for(uhd, FlowDetail::Normal), 4);
        assert_eq!(
            flow_size_for(uhd, FlowDetail::Normal),
            FlowSize {
                width: 960,
                height: 720
            }
        );
        assert_eq!(
            flow_levels(FlowSize {
                width: 128,
                height: 80
            }),
            vec![
                FlowSize {
                    width: 128,
                    height: 80
                },
                FlowSize {
                    width: 64,
                    height: 40
                }
            ]
        );
        assert_eq!(level_work(0, 2), (6, 2));
        assert_eq!(splat_packing_for(960 * 720), (21, 4.0, 1023));
    }
}
