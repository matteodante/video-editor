//! High dynamic range transfer functions and tone mapping, as WGSL for the passes and as f64 oracles for the tests.
//!
//! - PQ is SMPTE ST 2084 (ITU-R BT.2100): signal in [0, 1] against absolute luminance up to 10,000 cd/m².
//! - HLG is ARIB STD-B67 (ITU-R BT.2100): the OETF, its inverse and the display OOTF with a 1,000 cd/m² peak and
//!   system gamma 1.2 (75% HLG lands on 203 cd/m², ITU-R BT.2408 reference white).
//! - HDR to SDR runs the ITU-R BT.2390 EETF on the largest of R, G and B in the PQ domain (a source peak of 1,000
//!   cd/m² compressed to the 203 cd/m² of reference white, hue and saturation kept by scaling the three channels
//!   together), converts BT.2020 to BT.709, pulls out-of-gamut colours toward their luminance, and encodes the
//!   result with the sRGB curve: the display-referred convention every SDR picture of the engine follows.

/// ITU-R BT.2408 HDR reference white: the luminance an SDR 1.0 stands for.
pub const REFERENCE_WHITE_NITS: f64 = 203.0;
/// The mastering peak assumed for a PQ stream (its MaxCLL is not read) and the nominal peak of an HLG display.
pub const SOURCE_PEAK_NITS: f64 = 1000.0;

const PQ_M1: f64 = 2610.0 / 16384.0;
const PQ_M2: f64 = 2523.0 / 4096.0 * 128.0;
const PQ_C1: f64 = 3424.0 / 4096.0;
const PQ_C2: f64 = 2413.0 / 4096.0 * 32.0;
const PQ_C3: f64 = 2392.0 / 4096.0 * 32.0;
const HLG_A: f64 = 0.178_832_77;
const HLG_B: f64 = 0.284_668_92;
const HLG_C: f64 = 0.559_910_73;
const BT2020_LUMA: [f64; 3] = [0.2627, 0.6780, 0.0593];
const BT709_LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// PQ EOTF: signal to luminance as a fraction of 10,000 cd/m².
pub fn pq_eotf(e: f64) -> f64 {
    let p = e.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
    ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1)
}

/// PQ inverse EOTF: luminance as a fraction of 10,000 cd/m² to signal.
pub fn pq_inverse_eotf(y: f64) -> f64 {
    let ym = y.clamp(0.0, 1.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * ym) / (1.0 + PQ_C3 * ym)).powf(PQ_M2)
}

/// HLG OETF: normalized scene light in [0, 1] to signal.
pub fn hlg_oetf(e: f64) -> f64 {
    let e = e.max(0.0);
    if e <= 1.0 / 12.0 {
        (3.0 * e).sqrt()
    } else {
        HLG_A * (12.0 * e - HLG_B).ln() + HLG_C
    }
}

/// HLG inverse OETF: signal to normalized scene light in [0, 1].
pub fn hlg_inverse_oetf(e: f64) -> f64 {
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - HLG_C) / HLG_A).exp() + HLG_B) / 12.0
    }
}

/// HLG OOTF of BT.2100 for a display of peak `lw` cd/m²: scene light to display luminance in cd/m².
pub fn hlg_ootf_nits(scene: [f64; 3], lw: f64) -> [f64; 3] {
    let gamma = 1.2 + 0.42 * (lw / 1000.0).log10();
    let ys = dot(BT2020_LUMA, scene).max(0.0);
    let gain = if ys > 0.0 {
        lw * ys.powf(gamma - 1.0)
    } else {
        0.0
    };
    scene.map(|c| gain * c)
}

/// ITU-R BT.2390 EETF on a PQ signal: compresses `[0, src_peak]` into `[0, dst_peak]` (peaks in cd/m², black at 0),
/// linear below the knee, a Hermite spline above it.
pub fn bt2390_eetf(e: f64, src_peak: f64, dst_peak: f64) -> f64 {
    let src_pq = pq_inverse_eotf(src_peak / 10_000.0);
    let max_lum = pq_inverse_eotf(dst_peak / 10_000.0) / src_pq;
    let e1 = (e / src_pq).clamp(0.0, 1.0);
    let ks = 1.5 * max_lum - 0.5;
    let e2 = if e1 < ks {
        e1
    } else {
        let t = (e1 - ks) / (1.0 - ks);
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * ks
            + (t3 - 2.0 * t2 + t) * (1.0 - ks)
            + (-2.0 * t3 + 3.0 * t2) * max_lum
    };
    e2 * src_pq
}

/// The sRGB inverse EOTF (encoding), mirrored below 0.
pub fn srgb_encode(l: f64) -> f64 {
    let a = l.abs();
    let v = if a <= 0.003_130_8 {
        12.92 * a
    } else {
        1.055 * a.powf(1.0 / 2.4) - 0.055
    };
    v.copysign(l)
}

/// The sRGB EOTF (decoding), mirrored below 0.
pub fn srgb_decode(v: f64) -> f64 {
    let a = v.abs();
    let l = if a <= 0.040_45 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    l.copysign(v)
}

/// Pulls a linear colour with a negative channel toward its luminance until that channel reaches 0.
pub fn desaturate_into_gamut(rgb: [f64; 3], luma: [f64; 3]) -> [f64; 3] {
    let y = dot(luma, rgb).max(0.0);
    let lo = rgb[0].min(rgb[1]).min(rgb[2]);
    if lo >= 0.0 {
        return rgb;
    }
    let t = y / (y - lo);
    rgb.map(|c| y + (c - y) * t)
}

/// A BT.2020 R'G'B' PQ (`hlg == false`) or HLG (`hlg == true`) signal shown on an SDR BT.709 display: sRGB-encoded
/// code values in [0, 1]. `to_709` converts linear BT.2020 to linear BT.709.
pub fn hdr_to_sdr(signal: [f64; 3], hlg: bool, to_709: [[f64; 3]; 3]) -> [f64; 3] {
    let nits = if hlg {
        hlg_ootf_nits(signal.map(hlg_inverse_oetf), SOURCE_PEAK_NITS)
    } else {
        signal.map(|e| pq_eotf(e) * 10_000.0)
    };
    let m = nits[0].max(nits[1]).max(nits[2]);
    let relative = if m > 0.0 {
        let mapped = pq_eotf(bt2390_eetf(
            pq_inverse_eotf(m / 10_000.0),
            SOURCE_PEAK_NITS,
            REFERENCE_WHITE_NITS,
        )) * 10_000.0;
        nits.map(|c| c * mapped / m / REFERENCE_WHITE_NITS)
    } else {
        [0.0; 3]
    };
    let bt709 = [0, 1, 2].map(|i| dot(to_709[i], relative));
    desaturate_into_gamut(bt709, BT709_LUMA).map(|c| srgb_encode(c.clamp(0.0, 1.0)))
}

/// The PQ signal (BT.2020) of an HDR picture shown with extended range: linear BT.709 light with SDR reference white
/// at 1.0, so 1,000 cd/m² reads about 4.93. Negative channels carry the colours outside BT.709.
pub fn pq_to_extended_linear(signal: [f64; 3], to_709: [[f64; 3]; 3]) -> [f64; 3] {
    let relative = signal.map(|e| pq_eotf(e) * 10_000.0 / REFERENCE_WHITE_NITS);
    [0, 1, 2].map(|i| dot(to_709[i], relative))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The same functions in WGSL. `hdr_to_sdr` takes the BT.2020 to BT.709 rows as arguments, so each pass passes its own
/// uniform.
pub const HDR_WGSL: &str = r#"
const PQ_M1: f32 = 0.1593017578125;
const PQ_M2: f32 = 78.84375;
const PQ_C1: f32 = 0.8359375;
const PQ_C2: f32 = 18.8515625;
const PQ_C3: f32 = 18.6875;
const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;
const REFERENCE_WHITE_NITS: f32 = 203.0;
const SOURCE_PEAK_NITS: f32 = 1000.0;

fn pq_eotf(e: f32) -> f32 {
    let p = pow(clamp(e, 0.0, 1.0), 1.0 / PQ_M2);
    return pow(max(p - PQ_C1, 0.0) / (PQ_C2 - PQ_C3 * p), 1.0 / PQ_M1);
}

fn pq_inverse_eotf(y: f32) -> f32 {
    let ym = pow(clamp(y, 0.0, 1.0), PQ_M1);
    return pow((PQ_C1 + PQ_C2 * ym) / (1.0 + PQ_C3 * ym), PQ_M2);
}

fn hlg_oetf(e: f32) -> f32 {
    let x = max(e, 0.0);
    if x <= 1.0 / 12.0 { return sqrt(3.0 * x); }
    return HLG_A * log(12.0 * x - HLG_B) + HLG_C;
}

fn hlg_inverse_oetf(e: f32) -> f32 {
    let x = clamp(e, 0.0, 1.0);
    if x <= 0.5 { return x * x / 3.0; }
    return (exp((x - HLG_C) / HLG_A) + HLG_B) / 12.0;
}

fn hlg_ootf_nits(scene: vec3<f32>, lw: f32) -> vec3<f32> {
    let gamma = 1.2 + 0.42 * log(lw / 1000.0) / log(10.0);
    let ys = max(dot(vec3<f32>(0.2627, 0.6780, 0.0593), scene), 0.0);
    if ys <= 0.0 { return vec3<f32>(0.0); }
    return lw * pow(ys, gamma - 1.0) * scene;
}

fn bt2390_eetf(e: f32, src_peak: f32, dst_peak: f32) -> f32 {
    let src_pq = pq_inverse_eotf(src_peak / 10000.0);
    let max_lum = pq_inverse_eotf(dst_peak / 10000.0) / src_pq;
    let e1 = clamp(e / src_pq, 0.0, 1.0);
    let ks = 1.5 * max_lum - 0.5;
    var e2 = e1;
    if e1 >= ks {
        let t = (e1 - ks) / (1.0 - ks);
        let t2 = t * t;
        let t3 = t2 * t;
        e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks) + (-2.0 * t3 + 3.0 * t2) * max_lum;
    }
    return e2 * src_pq;
}

fn srgb_encode(l: f32) -> f32 {
    let a = abs(l);
    var v = 12.92 * a;
    if a > 0.0031308 { v = 1.055 * pow(a, 1.0 / 2.4) - 0.055; }
    return select(v, -v, l < 0.0);
}

fn srgb_decode(v: f32) -> f32 {
    let a = abs(v);
    var l = a / 12.92;
    if a > 0.04045 { l = pow((a + 0.055) / 1.055, 2.4); }
    return select(l, -l, v < 0.0);
}

fn desaturate_into_gamut(rgb: vec3<f32>, luma: vec3<f32>) -> vec3<f32> {
    let y = max(dot(luma, rgb), 0.0);
    let lo = min(min(rgb.r, rgb.g), rgb.b);
    if lo >= 0.0 { return rgb; }
    let t = y / (y - lo);
    return vec3<f32>(y) + (rgb - vec3<f32>(y)) * t;
}

fn hdr_to_sdr(signal: vec3<f32>, hlg: bool, r0: vec3<f32>, r1: vec3<f32>, r2: vec3<f32>) -> vec3<f32> {
    var nits: vec3<f32>;
    if hlg {
        let scene = vec3<f32>(hlg_inverse_oetf(signal.r), hlg_inverse_oetf(signal.g), hlg_inverse_oetf(signal.b));
        nits = hlg_ootf_nits(scene, SOURCE_PEAK_NITS);
    } else {
        nits = vec3<f32>(pq_eotf(signal.r), pq_eotf(signal.g), pq_eotf(signal.b)) * 10000.0;
    }
    let m = max(max(nits.r, nits.g), nits.b);
    var relative = vec3<f32>(0.0);
    if m > 0.0 {
        let mapped = pq_eotf(bt2390_eetf(pq_inverse_eotf(m / 10000.0), SOURCE_PEAK_NITS, REFERENCE_WHITE_NITS)) * 10000.0;
        relative = nits * (mapped / m / REFERENCE_WHITE_NITS);
    }
    let bt709 = vec3<f32>(dot(r0, relative), dot(r1, relative), dot(r2, relative));
    let c = clamp(desaturate_into_gamut(bt709, vec3<f32>(0.2126, 0.7152, 0.0722)), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec3<f32>(srgb_encode(c.r), srgb_encode(c.g), srgb_encode(c.b));
}

fn pq_to_extended_linear(signal: vec3<f32>, r0: vec3<f32>, r1: vec3<f32>, r2: vec3<f32>) -> vec3<f32> {
    let relative = vec3<f32>(pq_eotf(signal.r), pq_eotf(signal.g), pq_eotf(signal.b)) * (10000.0 / REFERENCE_WHITE_NITS);
    return vec3<f32>(dot(r0, relative), dot(r1, relative), dot(r2, relative));
}
"#;

#[cfg(test)]
mod tests;
