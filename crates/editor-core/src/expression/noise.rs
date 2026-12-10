//! Stable hashing and gradient noise for `random`, `gaussRandom`, `noise` and `wiggle`.
//!
//! Everything here is integer mixing and `+ - * floor`, never a platform math library call, so a
//! seed and a time give bit-identical results on every machine and in any evaluation order.

/// The SplitMix64 finalizer: a bijective mix with full avalanche.
pub(super) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// FNV-1a over bytes.
pub(super) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// Folds `value` into the hash `h`.
pub(super) fn combine(h: u64, value: u64) -> u64 {
    mix(h ^ mix(value.wrapping_add(0x9E37_79B9_7F4A_7C15)))
}

/// A hash as a uniform number in `0..1`.
pub(super) fn unit(h: u64) -> f64 {
    (h >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn gradient(seed: u64, lattice: i64) -> f64 {
    unit(combine(seed, lattice as u64)) * 2.0 - 1.0
}

/// Smooth 1D gradient (Perlin) noise in `-1..=1`, a pure function of `seed` and `x`.
///
/// Each integer lattice point `i` gets a gradient `g(i)` in `-1..1` from the seed. Between
/// `i0 = floor(x)` and `i0 + 1`, with `t = x - i0` and the quintic fade `s(t)`, the noise is
/// `2 * ((1 - s) * g(i0) * t + s * g(i0 + 1) * (t - 1))`. Bound: with `|g| <= 1` the inner term
/// is at most `h(t) = (1 - s) t + s (1 - t)`, and `h(t) - 1/2 = (t - 1/2)(1 - 2s)` is never
/// positive because the fade is symmetric (`s < 1/2` exactly when `t < 1/2`), so `|noise| <= 1`.
/// The result is clamped anyway so rounding can never step outside the bound. Non-finite input
/// gives 0.
pub(super) fn noise1d(seed: u64, x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let floor = x.floor();
    let t = x - floor;
    let i0 = floor as i64;
    let g0 = gradient(seed, i0);
    let g1 = gradient(seed, i0.wrapping_add(1));
    let s = fade(t);
    let value = 2.0 * ((1.0 - s) * g0 * t + s * g1 * (t - 1.0));
    value.clamp(-1.0, 1.0)
}

const NOISE3_SEED: u64 = 0x5EED_0FA3_15E5;

/// The twelve edge directions of a cube, the gradients of 3D Perlin noise.
const GRADIENTS: [[f64; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// 3D gradient noise in `-1..=1` for After Effects' `noise(value)`: a pure function of the
/// point (no seed, as in After Effects), smooth in every axis.
pub(super) fn noise3d(p: [f64; 3]) -> f64 {
    if p.iter().any(|v| !v.is_finite()) {
        return 0.0;
    }
    let floor = p.map(f64::floor);
    let t = [p[0] - floor[0], p[1] - floor[1], p[2] - floor[2]];
    let cell = floor.map(|v| v as i64);
    let corner = |dx: i64, dy: i64, dz: i64| {
        let mut h = NOISE3_SEED;
        h = combine(h, cell[0].wrapping_add(dx) as u64);
        h = combine(h, cell[1].wrapping_add(dy) as u64);
        h = combine(h, cell[2].wrapping_add(dz) as u64);
        let g = GRADIENTS
            .get((h % GRADIENTS.len() as u64) as usize)
            .copied()
            .unwrap_or([0.0; 3]);
        g[0] * (t[0] - dx as f64) + g[1] * (t[1] - dy as f64) + g[2] * (t[2] - dz as f64)
    };
    let s = t.map(fade);
    let lerp = |a: f64, b: f64, s: f64| a + (b - a) * s;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), s[0]);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), s[0]);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), s[0]);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), s[0]);
    let y0 = lerp(x00, x10, s[1]);
    let y1 = lerp(x01, x11, s[1]);
    lerp(y0, y1, s[2]).clamp(-1.0, 1.0)
}
