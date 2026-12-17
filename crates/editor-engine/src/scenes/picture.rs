//! A video frame reduced to what the analysis looks at: a small luma picture and an even smaller colour one.

use crate::tracker::GrayFrame;
use editor_types::{FrameInfo, PixelFormat, Range};

/// Width of the luma picture every measure is taken on, so none depends on the footage's resolution.
pub const LUMA_WIDTH: u32 = 320;
/// Width of the colour picture, the one the cut detector was tuned on.
pub const COLOR_WIDTH: u32 = 96;
/// The most source pixels averaged along each side of a small pixel: enough to settle sensor noise, where reading all 144
/// behind a pixel of 4K footage would cost more than decoding the frame.
const TAPS: usize = 4;

#[derive(Clone, Debug)]
pub struct Picture {
    pub seconds: f64,
    /// 0 is black and 1 white, whatever the footage's range.
    pub luma: GrayFrame,
    pub color_width: u32,
    pub color_height: u32,
    /// `color_width * color_height` RGB pixels.
    pub color: Vec<[u8; 3]>,
}

impl Picture {
    /// Builds the picture from 8-bit RGB pixels, `width * height` of them.
    pub fn from_rgb(
        seconds: f64,
        width: u32,
        height: u32,
        rgb: &[[u8; 3]],
    ) -> Result<Self, String> {
        let wanted = width as usize * height as usize;
        if wanted == 0 || rgb.len() != wanted {
            return Err(format!(
                "{} RGB pixels do not make a {width}x{height} picture",
                rgb.len()
            ));
        }
        let at = |x: usize, y: usize| rgb[y * width as usize + x].map(f32::from);
        let luma = shrink(width, height, LUMA_WIDTH, |x, y| {
            let [r, g, b] = at(x, y);
            [(0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0]
        });
        let color = shrink(width, height, COLOR_WIDTH, at);
        Self::assemble(seconds, luma, color)
    }

    /// Builds the picture from a decoded frame's planes, for one `turned` by a quarter on its side: the analysis then
    /// sees the width the viewer sees (as in a mirror, which no measure can tell).
    pub fn from_planes(
        info: &FrameInfo,
        planes: &[Vec<u8>; 2],
        turned: bool,
    ) -> Result<Self, String> {
        let (width, height) = (info.width as usize, info.height as usize);
        let bytes = info.format.bytes_per_sample() as usize;
        let chroma_width = width.div_ceil(2);
        let chroma_height = info.format.chroma_height(info.height) as usize;
        if width == 0
            || height == 0
            || planes[0].len() < width * height * bytes
            || planes[1].len() < chroma_width * chroma_height * 2 * bytes
        {
            return Err(format!("the {width}x{height} frame has truncated planes"));
        }
        let sample = |plane: &[u8], index: usize| -> f32 {
            if bytes == 1 {
                f32::from(plane[index]) / 255.0
            } else {
                // The 10-bit code sits in the word's high bits, so the word over 2^16 is the code over 1024.
                f32::from(u16::from_le_bytes([plane[index * 2], plane[index * 2 + 1]]) >> 6)
                    / 1023.0
            }
        };
        let full = info.color.range == Range::Full;
        let to_luma = move |y: f32| {
            if full { y } else { (y * 255.0 - 16.0) / 219.0 }
        };
        let chroma_row = |y: usize| match info.format {
            PixelFormat::P210 => y,
            PixelFormat::Nv12 | PixelFormat::P010 => y / 2,
        };
        let (shown_width, shown_height) = if turned {
            (info.height, info.width)
        } else {
            (info.width, info.height)
        };
        let stored = |x: usize, y: usize| if turned { (y, x) } else { (x, y) };
        let luma = shrink(shown_width, shown_height, LUMA_WIDTH, |x, y| {
            let (x, y) = stored(x, y);
            [to_luma(sample(&planes[0], y * width + x))]
        });
        let color = shrink(shown_width, shown_height, COLOR_WIDTH, |x, y| {
            let (x, y) = stored(x, y);
            let y_value = to_luma(sample(&planes[0], y * width + x));
            let at = (chroma_row(y).min(chroma_height - 1) * chroma_width + x / 2) * 2;
            let scale = if full { 1.0 } else { 255.0 / 224.0 };
            let cb = (sample(&planes[1], at) - 128.0 / 255.0) * scale;
            let cr = (sample(&planes[1], at + 1) - 128.0 / 255.0) * scale;
            [
                y_value + 1.5748 * cr,
                y_value - 0.187_324 * cb - 0.468_124 * cr,
                y_value + 1.8556 * cb,
            ]
            .map(|v| v.clamp(0.0, 1.0) * 255.0)
        });
        Self::assemble(info.seconds(), luma, color)
    }

    fn assemble(
        seconds: f64,
        (luma_width, luma_height, luma): (u32, u32, Vec<[f32; 1]>),
        (color_width, color_height, color): (u32, u32, Vec<[f32; 3]>),
    ) -> Result<Self, String> {
        Ok(Self {
            seconds,
            luma: GrayFrame::from_luma_f32(
                luma_width,
                luma_height,
                luma.into_iter().map(|[y]| y.clamp(0.0, 1.0)).collect(),
            )?,
            color_width,
            color_height,
            color: color
                .into_iter()
                .map(|pixel| pixel.map(|v| v.round() as u8))
                .collect(),
        })
    }
}

/// Averages `at` over the source area behind each pixel of a picture at most `max_width` wide of the same shape.
fn shrink<const N: usize>(
    width: u32,
    height: u32,
    max_width: u32,
    at: impl Fn(usize, usize) -> [f32; N],
) -> (u32, u32, Vec<[f32; N]>) {
    let out_width = width.min(max_width).max(1);
    let out_height =
        ((f64::from(height) * f64::from(out_width) / f64::from(width)).round() as u32).max(1);
    let taps = |source: u32, out: u32| -> Vec<Vec<usize>> {
        let cell = f64::from(source) / f64::from(out);
        let count = (cell.ceil() as usize).min(TAPS);
        (0..out)
            .map(|i| {
                (0..count)
                    .map(|tap| {
                        let offset = (tap as f64 + 0.5) / count as f64;
                        (((f64::from(i) + offset) * cell) as usize).min(source as usize - 1)
                    })
                    .collect()
            })
            .collect()
    };
    let columns = taps(width, out_width);
    let rows = taps(height, out_height);
    let mut out = Vec::with_capacity(columns.len() * rows.len());
    for ys in &rows {
        for xs in &columns {
            let mut sum = [0.0f32; N];
            for &y in ys {
                for &x in xs {
                    let value = at(x, y);
                    for (total, part) in sum.iter_mut().zip(value) {
                        *total += part;
                    }
                }
            }
            out.push(sum.map(|total| total / (xs.len() * ys.len()) as f32));
        }
    }
    (out_width, out_height, out)
}

/// What one picture says about itself, each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// How abrupt the edges are, whatever their number: 1 when every edge is one pixel wide.
    pub sharpness: f64,
    pub brightness: f64,
    /// The luma 95 pixels in 100 are below.
    pub highlights: f64,
    /// Share of the picture burnt to white.
    pub burnt: f64,
    pub colorfulness: f64,
}

impl Picture {
    pub fn look(&self) -> Look {
        let luma = &self.luma.data;
        let count = luma.len().max(1) as f64;
        let mut sorted: Vec<f64> = luma.iter().map(|&y| f64::from(y)).collect();
        Look {
            sharpness: edge_sharpness(&self.luma),
            brightness: sorted.iter().sum::<f64>() / count,
            burnt: sorted.iter().filter(|&&y| y >= BURNT).count() as f64 / count,
            highlights: super::motion::quantile(&mut sorted, 0.95),
            colorfulness: colorfulness(&self.color),
        }
    }
}

const BURNT: f64 = 0.98;

/// The mean, over the 8x8 blocks with a real edge in them, of the largest step between neighbours over the block's
/// whole range: 1 for a clean edge, a fraction when blur spreads the same range over many pixels.
fn edge_sharpness(luma: &GrayFrame) -> f64 {
    const BLOCK: usize = 8;
    const MIN_RANGE: f32 = 0.1;
    let (w, h) = (luma.width as usize, luma.height as usize);
    let (mut total, mut blocks) = (0.0, 0usize);
    for top in (0..h.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
        for left in (0..w.saturating_sub(BLOCK - 1)).step_by(BLOCK) {
            let (mut low, mut high, mut step) = (f32::MAX, f32::MIN, 0.0f32);
            for y in top..top + BLOCK {
                for x in left..left + BLOCK {
                    let here = luma.data[y * w + x];
                    low = low.min(here);
                    high = high.max(here);
                    if x + 1 < left + BLOCK {
                        step = step.max((luma.data[y * w + x + 1] - here).abs());
                    }
                    if y + 1 < top + BLOCK {
                        step = step.max((luma.data[(y + 1) * w + x] - here).abs());
                    }
                }
            }
            if high - low >= MIN_RANGE {
                total += f64::from(step / (high - low));
                blocks += 1;
            }
        }
    }
    total / blocks.max(1) as f64
}

/// Hasler and Süsstrunk's colourfulness (2003), over 100: their "extremely colourful" is 1.09.
fn colorfulness(pixels: &[[u8; 3]]) -> f64 {
    let count = pixels.len().max(1) as f64;
    let opponents = pixels.iter().map(|&rgb| {
        let [r, g, b] = rgb.map(f64::from);
        [r - g, 0.5 * (r + g) - b]
    });
    let (mut sum, mut squares) = ([0.0; 2], [0.0; 2]);
    for pair in opponents {
        for axis in 0..2 {
            sum[axis] += pair[axis];
            squares[axis] += pair[axis] * pair[axis];
        }
    }
    let mean = sum.map(|s| s / count);
    let spread: f64 = (0..2)
        .map(|axis| (squares[axis] / count - mean[axis] * mean[axis]).max(0.0))
        .sum::<f64>()
        .sqrt();
    ((spread + 0.3 * mean[0].hypot(mean[1])) / 100.0).min(1.0)
}
