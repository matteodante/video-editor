//! Hard cuts in a run of consecutive pictures: the adaptive detector, which looks for a change that is large on its
//! own and several times larger than the changes around it, so a fast pan raises its own bar.

use super::Picture;
use super::motion::Tracked;
use crate::tracker::GrayFrame;

/// A jump in hue, saturation and luma (each 0 to 255, averaged) below this is never a cut.
const MIN_CONTENT_SCORE: f64 = 15.0;
/// A cut's jump is at least this many times the typical change around it.
const ADAPTIVE_THRESHOLD: f64 = 3.0;
/// Changes on each side of a jump that make up "around it".
const WINDOW: usize = 2;
/// A picture this close to the one before the jump is the same shot come back: the jump was a flash.
const RETURN_SCORE: f64 = 10.0;
/// In a moving shot the picture after a flash is not quite the one before it: coming back this share of the way counts.
const RETURN_SHARE: f64 = 0.4;
/// The longest flash, and the shortest shot between two cuts.
const FLASH_SECONDS: f64 = 0.3;
const LOW_SATURATION: f64 = 8.0;

/// A picture's hue, saturation and luma, 0 to 255 each.
pub struct Features {
    pub seconds: f64,
    pixels: Vec<[f32; 3]>,
    /// How much of the picture has each of 512 colours.
    palette: Vec<f32>,
}

impl Features {
    pub fn of(picture: &Picture) -> Self {
        let mut palette = vec![0.0; 512];
        let share = 1.0 / picture.color.len().max(1) as f32;
        for &[r, g, b] in &picture.color {
            palette[usize::from(r >> 5) << 6 | usize::from(g >> 5) << 3 | usize::from(b >> 5)] +=
                share;
        }
        Self {
            seconds: picture.seconds,
            palette,
            pixels: picture
                .color
                .iter()
                .map(|&rgb| hue_saturation_luma(rgb))
                .collect(),
        }
    }

    /// How much of the picture changed colour, wherever it is in the frame: 0 for the same colours, 1 for none shared.
    pub fn recolored(&self, other: &Self) -> f64 {
        let total: f32 = self
            .palette
            .iter()
            .zip(&other.palette)
            .map(|(a, b)| (a - b).abs())
            .sum();
        f64::from(total) / 2.0
    }

    /// How different two pictures are, pixel by pixel: 0 for the same picture.
    pub fn distance(&self, other: &Self) -> f64 {
        let mut total = 0.0f64;
        for (a, b) in self.pixels.iter().zip(&other.pixels) {
            let around = (a[0] - b[0]).abs();
            let hue = around.min(255.0 - around);
            if f64::from(a[1].max(b[1])) >= LOW_SATURATION {
                total += f64::from(hue) * 2.0;
            }
            total += f64::from((a[1] - b[1]).abs() + (a[2] - b[2]).abs());
        }
        total / (self.pixels.len().max(1) as f64 * 3.0)
    }
}

fn hue_saturation_luma(rgb: [u8; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let hue = if delta <= 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    } / 6.0;
    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    [hue, saturation, 0.299 * r + 0.587 * g + 0.114 * b].map(|v| v * 255.0)
}

/// Consecutive pictures, to find the hard cuts among them. It keeps no picture longer than a flash lasts.
#[derive(Default)]
pub struct Run {
    /// From each picture to the next.
    jumps: Vec<Jump>,
    /// The last picture, and its luma.
    last: Option<(Features, GrayFrame)>,
    /// The pictures before jumps recent enough to turn out flashes, with the index of each jump.
    open: Vec<(usize, Features)>,
}

struct Jump {
    /// When the picture after the jump is.
    at: f64,
    score: f64,
    /// The sun comes out or a light goes on: everything changes colour and stays where it was.
    light: bool,
    /// When the shot before the jump is back, soon enough for a flash.
    back: Option<f64>,
}

impl Run {
    pub fn push(&mut self, picture: Picture) {
        let features = Features::of(&picture);
        self.open
            .retain(|(index, _)| features.seconds <= self.jumps[*index].at + FLASH_SECONDS);
        for (index, before) in &self.open {
            let jump = &mut self.jumps[*index];
            if jump.back.is_none()
                && before.distance(&features) <= RETURN_SCORE.max(jump.score * RETURN_SHARE)
            {
                jump.back = Some(features.seconds);
            }
        }
        if let Some((before, luma)) = self.last.take() {
            let score = before.distance(&features);
            let light = score >= MIN_CONTENT_SCORE
                && Tracked::new(&even_light(&luma))
                    .flow_to(&Tracked::new(&even_light(&picture.luma)))
                    .is_sure();
            if score >= MIN_CONTENT_SCORE && !light {
                self.open.push((self.jumps.len(), before));
            }
            self.jumps.push(Jump {
                at: features.seconds,
                score,
                light,
                back: None,
            });
        }
        self.last = Some((features, picture.luma));
    }

    /// Whether the pictures to come may still change what the ones so far say.
    pub fn is_open(&self) -> bool {
        self.open.iter().any(|(index, _)| {
            self.jumps[*index].back.is_none() && self.ratio(*index) >= ADAPTIVE_THRESHOLD
        })
    }

    /// Each cut as the time of the first picture after it and a confidence of 0.5 to 1.
    pub fn cuts(&self) -> Vec<(f64, f64)> {
        let mut found: Vec<(f64, f64, f64)> = Vec::new();
        let mut flash_until = f64::NEG_INFINITY;
        for (index, jump) in self.jumps.iter().enumerate() {
            if jump.score < MIN_CONTENT_SCORE || jump.light || jump.at <= flash_until {
                continue;
            }
            let ratio = self.ratio(index);
            if ratio < ADAPTIVE_THRESHOLD {
                continue;
            }
            if let Some(back) = jump.back {
                flash_until = back;
                continue;
            }
            let confidence = 0.5
                + 0.25 * ((jump.score - MIN_CONTENT_SCORE) / MIN_CONTENT_SCORE).tanh()
                + 0.25 * ((ratio - ADAPTIVE_THRESHOLD) / ADAPTIVE_THRESHOLD).tanh();
            match found.last_mut() {
                Some(last) if jump.at - last.0 < FLASH_SECONDS => {
                    if jump.score > last.2 {
                        *last = (jump.at, confidence, jump.score);
                    }
                }
                _ => found.push((jump.at, confidence, jump.score)),
            }
        }
        found.into_iter().map(|(at, sure, _)| (at, sure)).collect()
    }

    /// How many times larger than the changes around it the jump at `index` is.
    fn ratio(&self, index: usize) -> f64 {
        let from = index.saturating_sub(WINDOW);
        let around = &self.jumps[from..(index + WINDOW + 1).min(self.jumps.len())];
        let score = self.jumps[index].score;
        let others = around.iter().map(|jump| jump.score).sum::<f64>() - score;
        score / (others / (around.len() - 1).max(1) as f64).max(1.0)
    }
}

/// `luma` at a set brightness and contrast, so the same view in another light is the same picture.
fn even_light(luma: &GrayFrame) -> GrayFrame {
    let count = luma.data.len().max(1) as f32;
    let mean = luma.data.iter().sum::<f32>() / count;
    let spread = (luma.data.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / count).sqrt();
    let mut even = luma.clone();
    for value in &mut even.data {
        *value = 0.5 + (*value - mean) * 0.2 / spread.max(1e-3);
    }
    even
}
