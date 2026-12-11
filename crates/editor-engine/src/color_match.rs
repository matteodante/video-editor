use editor_core::effects::Param;
use std::collections::BTreeMap;

/// ASC CDL (Color Decision List) parameters: Slope, Offset, Power, and Saturation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AscCdl {
    pub slope: [f32; 3],
    pub offset: [f32; 3],
    pub power: [f32; 3],
    pub saturation: f32,
}

impl Default for AscCdl {
    fn default() -> Self {
        Self::identity()
    }
}

impl AscCdl {
    pub const fn identity() -> Self {
        Self {
            slope: [1.0, 1.0, 1.0],
            offset: [0.0, 0.0, 0.0],
            power: [1.0, 1.0, 1.0],
            saturation: 1.0,
        }
    }

    /// Converts this CDL into `gpu-color-match` effect parameters with neutral manual Lift/Gamma/Gain.
    pub fn to_effect_params(&self, strength: f64) -> BTreeMap<String, Param> {
        let mut params = BTreeMap::new();
        params.insert("slopeR".into(), Param::Number(f64::from(self.slope[0])));
        params.insert("slopeG".into(), Param::Number(f64::from(self.slope[1])));
        params.insert("slopeB".into(), Param::Number(f64::from(self.slope[2])));
        params.insert("offsetR".into(), Param::Number(f64::from(self.offset[0])));
        params.insert("offsetG".into(), Param::Number(f64::from(self.offset[1])));
        params.insert("offsetB".into(), Param::Number(f64::from(self.offset[2])));
        params.insert("powerR".into(), Param::Number(f64::from(self.power[0])));
        params.insert("powerG".into(), Param::Number(f64::from(self.power[1])));
        params.insert("powerB".into(), Param::Number(f64::from(self.power[2])));
        params.insert(
            "saturation".into(),
            Param::Number(f64::from(self.saturation)),
        );
        params.insert("lift".into(), Param::Number(0.0));
        params.insert("gamma".into(), Param::Number(1.0));
        params.insert("gain".into(), Param::Number(1.0));
        params.insert("strength".into(), Param::Number(strength.clamp(0.0, 1.0)));
        params
    }

    /// Packs the 64-byte uniform buffer matching `ColorMatchParams` in `gpu-color-match.wgsl`.
    pub fn to_uniform_bytes(&self, strength: f32) -> Vec<u8> {
        let words: [f32; 16] = [
            self.slope[0],
            self.slope[1],
            self.slope[2],
            self.saturation,
            self.offset[0],
            self.offset[1],
            self.offset[2],
            0.0, // lift (neutral)
            self.power[0],
            self.power[1],
            self.power[2],
            1.0, // gamma (neutral)
            1.0, // gain (neutral)
            strength.clamp(0.0, 1.0),
            0.0,
            0.0,
        ];
        words.into_iter().flat_map(f32::to_le_bytes).collect()
    }
}

/// Output of automatic Shot Color Match from a source frame to a reference frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotColorMatchResult {
    pub cdl: AscCdl,
    /// Display-friendly Lift / Gamma / Gain equivalents derived from `cdl`.
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
    pub source_luma_mean: f32,
    pub reference_luma_mean: f32,
    pub sample_count: u32,
}

impl Default for ShotColorMatchResult {
    fn default() -> Self {
        Self::identity()
    }
}

impl ShotColorMatchResult {
    pub const fn identity() -> Self {
        Self {
            cdl: AscCdl::identity(),
            lift: [0.0, 0.0, 0.0],
            gamma: [1.0, 1.0, 1.0],
            gain: [1.0, 1.0, 1.0],
            source_luma_mean: 0.0,
            reference_luma_mean: 0.0,
            sample_count: 0,
        }
    }
}

const MAX_SOLVER_SAMPLES: usize = 65_536;
const QUANTILES: [f64; 17] = [
    0.03, 0.07, 0.12, 0.18, 0.24, 0.30, 0.36, 0.42, 0.48, 0.54, 0.60, 0.66, 0.72, 0.78, 0.84, 0.90,
    0.95,
];

fn luma_709(r: f64, g: f64, b: f64) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn collect_inlier_rgb(pixels: &[[f32; 4]]) -> Vec<[f64; 3]> {
    if pixels.is_empty() {
        return Vec::new();
    }
    let stride = pixels.len().div_ceil(MAX_SOLVER_SAMPLES).max(1);
    let mut raw: Vec<([f64; 3], f64)> = Vec::with_capacity(pixels.len().min(MAX_SOLVER_SAMPLES));
    for px in pixels.iter().step_by(stride) {
        if !px.iter().all(|v| v.is_finite()) || px[3] < 0.5 {
            continue;
        }
        let r = f64::from(px[0]).max(0.0);
        let g = f64::from(px[1]).max(0.0);
        let b = f64::from(px[2]).max(0.0);
        let y = luma_709(r, g, b);
        raw.push(([r, g, b], y));
    }
    if raw.is_empty() {
        return Vec::new();
    }

    // Reject extreme HDR specular highlights above the 98th luminance percentile (> 1.0)
    // so specular spikes do not skew tonal or white-balance estimation.
    let mut lumas: Vec<f64> = raw.iter().map(|&(_, y)| y).collect();
    lumas.sort_by(f64::total_cmp);
    let p98_idx = ((lumas.len() - 1) as f64 * 0.98).round() as usize;
    let y_cap = lumas[p98_idx.min(lumas.len() - 1)].max(1.0);

    let filtered: Vec<[f64; 3]> = raw
        .iter()
        .filter(|&&(_, y)| y <= y_cap + 1.0e-6)
        .map(|&(rgb, _)| rgb)
        .collect();
    if filtered.len() >= 8 {
        filtered
    } else {
        raw.into_iter().map(|(rgb, _)| rgb).collect()
    }
}

fn sorted_quantiles(values: &mut [f64]) -> [f64; QUANTILES.len()] {
    values.sort_by(f64::total_cmp);
    let last = values.len().saturating_sub(1);
    let mut out = [0.0; QUANTILES.len()];
    if values.is_empty() {
        return out;
    }
    for (idx, &q) in QUANTILES.iter().enumerate() {
        let pos = q * last as f64;
        let lo = (pos.floor() as usize).min(last);
        let hi = (lo + 1).min(last);
        let frac = pos - lo as f64;
        out[idx] = values[lo] * (1.0 - frac) + values[hi] * frac;
    }
    out
}

/// Variable-projection solver for a single channel:
/// Given candidate `power`, solves exact linear least squares for `(slope, offset)` on
/// `R^(1/power) ≈ slope * S + offset`, then returns `(slope, offset, forward_loss)`.
fn fit_linear_for_power(src_q: &[f64], ref_q: &[f64], power: f64) -> (f64, f64, f64) {
    let n = src_q.len().min(ref_q.len());
    if n == 0 {
        return (1.0, 0.0, 0.0);
    }
    let inv_p = 1.0 / power.max(0.05);
    let mut mean_s = 0.0;
    let mut mean_z = 0.0;
    let mut z_vals = [0.0; QUANTILES.len()];
    for i in 0..n {
        let z = ref_q[i].max(0.0).powf(inv_p);
        z_vals[i] = z;
        mean_s += src_q[i];
        mean_z += z;
    }
    mean_s /= n as f64;
    mean_z /= n as f64;

    let mut var_s = 0.0;
    let mut cov_sz = 0.0;
    for i in 0..n {
        let ds = src_q[i] - mean_s;
        let dz = z_vals[i] - mean_z;
        var_s += ds * ds;
        cov_sz += ds * dz;
    }

    let (slope, offset) = if var_s > 1.0e-10 {
        let sl = (cov_sz / var_s).clamp(0.05, 10.0);
        let off = (mean_z - sl * mean_s).clamp(-1.0, 1.0);
        (sl, off)
    } else if mean_s > 1.0e-4 {
        let sl = (mean_z / mean_s).clamp(0.05, 10.0);
        (sl, 0.0)
    } else {
        (1.0, (mean_z - mean_s).clamp(-1.0, 1.0))
    };

    let mut loss = 0.0;
    for i in 0..n {
        let pred = (src_q[i] * slope + offset).max(0.0).powf(power);
        let diff = pred - ref_q[i];
        loss += diff * diff;
    }
    // Tiny regularization towards power = 1.0 breaks flat-valley degeneracies on pure linear shifts.
    loss += 1.0e-7 * (power - 1.0) * (power - 1.0);
    (slope, offset, loss)
}

fn solve_channel_sop(src_q: &[f64], ref_q: &[f64]) -> (f64, f64, f64) {
    let min_log_p = 0.30f64.ln();
    let max_log_p = 3.30f64.ln();
    let grid_steps = 36usize;

    let mut best_idx = 0usize;
    let mut best_loss = f64::INFINITY;
    for i in 0..=grid_steps {
        let t = i as f64 / grid_steps as f64;
        let p = (min_log_p + t * (max_log_p - min_log_p)).exp();
        let (_, _, loss) = fit_linear_for_power(src_q, ref_q, p);
        if loss < best_loss {
            best_loss = loss;
            best_idx = i;
        }
    }

    let lo_idx = best_idx.saturating_sub(1);
    let hi_idx = (best_idx + 1).min(grid_steps);
    let mut a = min_log_p + (lo_idx as f64 / grid_steps as f64) * (max_log_p - min_log_p);
    let mut b = min_log_p + (hi_idx as f64 / grid_steps as f64) * (max_log_p - min_log_p);

    // Golden-section search in log(power) for deterministic global refinement.
    const INV_PHI: f64 = 0.618_033_988_749_894_9;
    let mut c = b - INV_PHI * (b - a);
    let mut d = a + INV_PHI * (b - a);
    let mut fc = fit_linear_for_power(src_q, ref_q, c.exp()).2;
    let mut fd = fit_linear_for_power(src_q, ref_q, d.exp()).2;
    for _ in 0..24 {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - INV_PHI * (b - a);
            fc = fit_linear_for_power(src_q, ref_q, c.exp()).2;
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + INV_PHI * (b - a);
            fd = fit_linear_for_power(src_q, ref_q, d.exp()).2;
        }
    }

    let best_p = (0.5 * (a + b)).exp().clamp(0.25, 4.0);
    let (slope, offset, _) = fit_linear_for_power(src_q, ref_q, best_p);
    (slope, offset, best_p)
}

fn mean_chroma(pixels: &[[f64; 3]]) -> f64 {
    if pixels.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0;
    for &[r, g, b] in pixels {
        let y = luma_709(r, g, b);
        let dr = r - y;
        let dg = g - y;
        let db = b - y;
        sum += (dr * dr + dg * dg + db * db).sqrt();
    }
    sum / pixels.len() as f64
}

/// Computes automatic Shot Color Match (ASC CDL + Lift/Gamma/Gain equivalents)
/// mapping `source_rgba` toward `reference_rgba` using outlier-clipped quantile matching
/// and variable-projection nonlinear least squares.
pub fn compute_shot_color_match(
    source_rgba: &[[f32; 4]],
    reference_rgba: &[[f32; 4]],
) -> ShotColorMatchResult {
    let src_rgb = collect_inlier_rgb(source_rgba);
    let ref_rgb = collect_inlier_rgb(reference_rgba);
    if src_rgb.is_empty() || ref_rgb.is_empty() {
        return ShotColorMatchResult::identity();
    }

    let source_luma_mean = (src_rgb
        .iter()
        .map(|&[r, g, b]| luma_709(r, g, b))
        .sum::<f64>()
        / src_rgb.len() as f64) as f32;
    let reference_luma_mean = (ref_rgb
        .iter()
        .map(|&[r, g, b]| luma_709(r, g, b))
        .sum::<f64>()
        / ref_rgb.len() as f64) as f32;

    let mut slope = [1.0f64; 3];
    let mut offset = [0.0f64; 3];
    let mut power = [1.0f64; 3];

    for ch in 0..3 {
        let mut s_vals: Vec<f64> = src_rgb.iter().map(|p| p[ch]).collect();
        let mut r_vals: Vec<f64> = ref_rgb.iter().map(|p| p[ch]).collect();
        let s_q = sorted_quantiles(&mut s_vals);
        let r_q = sorted_quantiles(&mut r_vals);
        let (sl, off, pw) = solve_channel_sop(&s_q, &r_q);
        slope[ch] = sl;
        offset[ch] = off;
        power[ch] = pw;
    }

    // Estimate residual saturation ratio after applying per-channel SOP.
    let sop_src: Vec<[f64; 3]> = src_rgb
        .iter()
        .map(|&[r, g, b]| {
            [
                (r * slope[0] + offset[0]).max(0.0).powf(power[0]),
                (g * slope[1] + offset[1]).max(0.0).powf(power[1]),
                (b * slope[2] + offset[2]).max(0.0).powf(power[2]),
            ]
        })
        .collect();
    let chroma_sop = mean_chroma(&sop_src);
    let chroma_ref = mean_chroma(&ref_rgb);
    let saturation = if chroma_sop > 0.01 && chroma_ref > 0.01 {
        let raw = (chroma_ref / chroma_sop).clamp(0.25, 2.5);
        if (raw - 1.0).abs() < 0.015 { 1.0 } else { raw }
    } else {
        1.0
    };

    let cdl = AscCdl {
        slope: [slope[0] as f32, slope[1] as f32, slope[2] as f32],
        offset: [offset[0] as f32, offset[1] as f32, offset[2] as f32],
        power: [power[0] as f32, power[1] as f32, power[2] as f32],
        saturation: saturation as f32,
    };

    let lift = cdl.offset;
    let gamma = [
        (1.0 / cdl.power[0].max(0.05)),
        (1.0 / cdl.power[1].max(0.05)),
        (1.0 / cdl.power[2].max(0.05)),
    ];
    let gain = [
        (cdl.slope[0] + cdl.offset[0]).max(0.0),
        (cdl.slope[1] + cdl.offset[1]).max(0.0),
        (cdl.slope[2] + cdl.offset[2]).max(0.0),
    ];

    ShotColorMatchResult {
        cdl,
        lift,
        gamma,
        gain,
        source_luma_mean,
        reference_luma_mean,
        sample_count: src_rgb.len().min(u32::MAX as usize) as u32,
    }
}

/// Convenience entry point accepting packed 8-bit RGBA buffers (`[R, G, B, A, ...]`).
pub fn compute_shot_color_match_rgba8(
    source_rgba8: &[u8],
    reference_rgba8: &[u8],
) -> ShotColorMatchResult {
    let to_f32 = |bytes: &[u8]| -> Vec<[f32; 4]> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                [
                    f32::from(c[0]) / 255.0,
                    f32::from(c[1]) / 255.0,
                    f32::from(c[2]) / 255.0,
                    f32::from(c[3]) / 255.0,
                ]
            })
            .collect()
    };
    let src = to_f32(source_rgba8);
    let dst = to_f32(reference_rgba8);
    compute_shot_color_match(&src, &dst)
}

/// Applies an ASC CDL in `f64` (matching `gpu-color-match.wgsl` at neutral lift/gamma/gain).
pub fn apply_cdl_f64(rgb: [f64; 3], cdl: &AscCdl, strength: f64) -> [f64; 3] {
    let orig = [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
    let mut sop = [0.0; 3];
    for ch in 0..3 {
        let sl = f64::from(cdl.slope[ch]).max(0.0);
        let off = f64::from(cdl.offset[ch]);
        let pw = f64::from(cdl.power[ch]).max(0.05);
        sop[ch] = (orig[ch] * sl + off).max(0.0).powf(pw);
    }
    let y = luma_709(sop[0], sop[1], sop[2]);
    let sat = f64::from(cdl.saturation).max(0.0);
    let graded = [
        y + (sop[0] - y) * sat,
        y + (sop[1] - y) * sat,
        y + (sop[2] - y) * sat,
    ];
    let k = strength.clamp(0.0, 1.0);
    [
        (orig[0] + (graded[0] - orig[0]) * k).max(0.0),
        (orig[1] + (graded[1] - orig[1]) * k).max(0.0),
        (orig[2] + (graded[2] - orig[2]) * k).max(0.0),
    ]
}

fn srgb_channel_to_linear(v: f64) -> f64 {
    let c = v.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts display sRGB `[0, 1]` to CIE L*a*b* (D65 illuminant).
pub fn srgb_to_lab(rgb: [f64; 3]) -> [f64; 3] {
    let r = srgb_channel_to_linear(rgb[0]);
    let g = srgb_channel_to_linear(rgb[1]);
    let b = srgb_channel_to_linear(rgb[2]);

    // Rec.709 / sRGB linear to CIE XYZ (D65)
    let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;

    let f = |t: f64| -> f64 {
        const EPSILON: f64 = 216.0 / 24389.0;
        const KAPPA: f64 = 24389.0 / 27.0;
        if t > EPSILON {
            t.cbrt()
        } else {
            (KAPPA * t + 16.0) / 116.0
        }
    };
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE76 Delta-E between two CIE L*a*b* triples.
pub fn delta_e_76(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    let dl = lab1[0] - lab2[0];
    let da = lab1[1] - lab2[1];
    let db = lab1[2] - lab2[2];
    (dl * dl + da * da + db * db).sqrt()
}

/// CIEDE2000 perceptual color difference between two CIE L*a*b* triples.
pub fn delta_e_2000(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    let [l1, a1, b1] = lab1;
    let [l2, a2, b2] = lab2;
    let c1 = (a1 * a1 + b1 * b1).sqrt();
    let c2 = (a2 * a2 + b2 * b2).sqrt();
    let c_bar = 0.5 * (c1 + c2);
    let c_bar7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c_bar7 / (c_bar7 + 25.0f64.powi(7))).sqrt());
    let a1p = (1.0 + g) * a1;
    let a2p = (1.0 + g) * a2;
    let c1p = (a1p * a1p + b1 * b1).sqrt();
    let c2p = (a2p * a2p + b2 * b2).sqrt();

    let h_deg = |ap: f64, b: f64| -> f64 {
        if ap.abs() < 1.0e-12 && b.abs() < 1.0e-12 {
            0.0
        } else {
            b.atan2(ap).to_degrees().rem_euclid(360.0)
        }
    };
    let h1p = h_deg(a1p, b1);
    let h2p = h_deg(a2p, b2);

    let dlp = l2 - l1;
    let dcp = c2p - c1p;
    let dhp = if c1p * c2p == 0.0 {
        0.0
    } else {
        let diff = h2p - h1p;
        if diff.abs() <= 180.0 {
            diff
        } else if diff > 180.0 {
            diff - 360.0
        } else {
            diff + 360.0
        }
    };
    let d_big_hp = 2.0 * (c1p * c2p).sqrt() * (dhp * 0.5).to_radians().sin();

    let l_bar_p = 0.5 * (l1 + l2);
    let c_bar_p = 0.5 * (c1p + c2p);
    let h_bar_p = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        0.5 * (h1p + h2p)
    } else if h1p + h2p < 360.0 {
        0.5 * (h1p + h2p + 360.0)
    } else {
        0.5 * (h1p + h2p - 360.0)
    };

    let t = 1.0 - 0.17 * (h_bar_p - 30.0).to_radians().cos()
        + 0.24 * (2.0 * h_bar_p).to_radians().cos()
        + 0.32 * (3.0 * h_bar_p + 6.0).to_radians().cos()
        - 0.20 * (4.0 * h_bar_p - 63.0).to_radians().cos();

    let d_theta = 30.0 * (-((h_bar_p - 275.0) / 25.0).powi(2)).exp();
    let c_bar_p7 = c_bar_p.powi(7);
    let rc = 2.0 * (c_bar_p7 / (c_bar_p7 + 25.0f64.powi(7))).sqrt();
    let l50_sq = (l_bar_p - 50.0).powi(2);
    let sl = 1.0 + (0.015 * l50_sq) / (20.0 + l50_sq).sqrt();
    let sc = 1.0 + 0.045 * c_bar_p;
    let sh = 1.0 + 0.015 * c_bar_p * t;
    let rt = -(2.0 * d_theta).to_radians().sin() * rc;

    let tl = dlp / sl;
    let tc = dcp / sc;
    let th = d_big_hp / sh;
    (tl * tl + tc * tc + th * th + rt * tc * th).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_frames_produce_identity_cdl() {
        let mut pixels = Vec::new();
        for i in 0..256 {
            let t = i as f32 / 255.0;
            pixels.push([t, (t * 0.8 + 0.1).min(1.0), (1.0 - t) * 0.9, 1.0]);
        }
        let res = compute_shot_color_match(&pixels, &pixels);
        for ch in 0..3 {
            assert!((res.cdl.slope[ch] - 1.0).abs() < 1e-3, "{:?}", res.cdl);
            assert!(res.cdl.offset[ch].abs() < 1e-3, "{:?}", res.cdl);
            assert!((res.cdl.power[ch] - 1.0).abs() < 1e-3, "{:?}", res.cdl);
        }
        assert!((res.cdl.saturation - 1.0).abs() < 1e-3);
    }

    #[test]
    fn specular_highlights_do_not_skew_color_match() {
        let mut reference = Vec::new();
        let mut source = Vec::new();
        for i in 0..1000 {
            let r = ((i % 25) as f32 / 24.0) * 0.75 + 0.08;
            let g = (((i / 25) % 20) as f32 / 19.0) * 0.75 + 0.08;
            let b = (((i / 50) % 20) as f32 / 19.0) * 0.75 + 0.08;
            reference.push([r, g, b, 1.0]);
            // Shift source cooler and darker, plus inject 1% extreme HDR speculars
            if i % 100 == 0 {
                source.push([12.0, 12.0, 12.0, 1.0]);
            } else {
                source.push([r * 0.75, g * 0.85, (b * 1.1).min(1.0), 1.0]);
            }
        }
        let res = compute_shot_color_match(&source, &reference);
        assert!(
            res.cdl.slope[0] > 1.15 && res.cdl.slope[0] < 1.55,
            "red slope should recover ~1.33, got {:?}",
            res.cdl
        );
        assert!(
            res.cdl.slope[2] > 0.75 && res.cdl.slope[2] < 1.05,
            "blue slope should recover ~0.91, got {:?}",
            res.cdl
        );
    }
}
