use num_bigint::BigInt;
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pub num: i64,
    pub den: i64,
}

impl Rate {
    pub const fn new(num: i64, den: i64) -> Self {
        Self { num, den }
    }

    pub fn normalized(self) -> Self {
        if self.num == 0 && self.den == 0 {
            return Self { num: 0, den: 1 };
        }
        let g = self.num.gcd(&self.den);
        if g == 0 {
            return Self { num: 0, den: 1 };
        }
        let (num, den) = if self.den < 0 {
            (-self.num / g, -self.den / g)
        } else {
            (self.num / g, self.den / g)
        };
        Self { num, den }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fraction {
    pub num: BigInt,
    pub den: BigInt,
}

impl Fraction {
    pub fn new(num: impl Into<BigInt>, den: impl Into<BigInt>) -> Self {
        let mut n: BigInt = num.into();
        let mut d: BigInt = den.into();
        assert!(!d.is_zero(), "fraction: den must not be 0");
        if d.is_negative() {
            n = -n;
            d = -d;
        }
        let g = n.gcd(&d);
        if g.is_zero() || g.is_one() {
            Fraction { num: n, den: d }
        } else {
            Fraction {
                num: n / &g,
                den: d / &g,
            }
        }
    }

    pub fn integer(n: impl Into<BigInt>) -> Self {
        Fraction {
            num: n.into(),
            den: BigInt::one(),
        }
    }

    pub fn zero() -> Self {
        Self::integer(0)
    }

    pub fn add(&self, b: &Fraction) -> Fraction {
        if self.den == b.den {
            return Fraction::new(&self.num + &b.num, self.den.clone());
        }
        Fraction::new(&self.num * &b.den + &b.num * &self.den, &self.den * &b.den)
    }

    pub fn sub(&self, b: &Fraction) -> Fraction {
        if self.den == b.den {
            return Fraction::new(&self.num - &b.num, self.den.clone());
        }
        Fraction::new(&self.num * &b.den - &b.num * &self.den, &self.den * &b.den)
    }

    pub fn mul(&self, b: &Fraction) -> Fraction {
        Fraction::new(&self.num * &b.num, &self.den * &b.den)
    }

    pub fn floor(&self) -> BigInt {
        self.num.div_floor(&self.den)
    }

    pub fn ceil(&self) -> BigInt {
        -((-&self.num).div_floor(&self.den))
    }

    fn abs(&self) -> Fraction {
        Fraction {
            num: self.num.abs(),
            den: self.den.clone(),
        }
    }
}

impl Ord for Fraction {
    fn cmp(&self, b: &Fraction) -> Ordering {
        (&self.num * &b.den).cmp(&(&b.num * &self.den))
    }
}

impl PartialOrd for Fraction {
    fn partial_cmp(&self, b: &Fraction) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}

const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

pub fn fraction_to_f64(value: &Fraction) -> f64 {
    let magnitude = value.num.abs();
    let limit = BigInt::from(MAX_SAFE as i64);
    if magnitude <= limit && value.den <= limit {
        return value.num.to_f64().unwrap_or(0.0) / value.den.to_f64().unwrap_or(1.0);
    }
    let shift = 64 - (magnitude.bits() as i64 - value.den.bits() as i64);
    let scaled = if shift >= 0 {
        (&magnitude << shift as u64) / &value.den
    } else {
        &magnitude / (&value.den << (-shift) as u64)
    };
    let rounded = scaled.to_u128().unwrap_or(0) as f64;
    let exponent = 1023 - shift;
    assert!(
        (1..2047).contains(&exponent),
        "fraction_to_f64: {value:?} is outside the doubles this port scales"
    );
    let result = rounded * f64::from_bits((exponent as u64) << 52);
    if value.num.is_negative() {
        -result
    } else {
        result
    }
}

pub fn floor_scaled_frames(frames: i64, speed: &Fraction, source: Rate, project: Rate) -> i64 {
    let (source, project) = (source.normalized(), project.normalized());
    let speed_num = speed.num.to_f64().unwrap_or(0.0);
    let speed_den = speed.den.to_f64().unwrap_or(1.0);
    let numerator = frames as f64 * speed_num * source.num as f64 * project.den as f64;
    let denominator = speed_den * source.den as f64 * project.num as f64;
    if numerator.abs() <= MAX_SAFE && denominator <= MAX_SAFE {
        return (numerator / denominator).floor() as i64;
    }
    Fraction::new(
        BigInt::from(frames) * &speed.num * source.num * project.den,
        &speed.den * source.den * project.num,
    )
    .floor()
    .to_i64()
    .unwrap_or(0)
}

pub fn rate_ratio(source: Rate, project: Rate) -> Fraction {
    Fraction::new(
        BigInt::from(source.num) * project.den,
        BigInt::from(source.den) * project.num,
    )
}

pub const MAX_SPEED_DENOMINATOR: i64 = 1 << 23;

fn dyadic(value: f64) -> Fraction {
    let mut scaled = value;
    let mut exponent = 0u32;
    while scaled.fract() != 0.0 {
        scaled *= 2.0;
        exponent += 1;
    }
    let n = BigInt::from(scaled as u128);
    Fraction::new(n, BigInt::one() << exponent)
}

struct Walk {
    previous: (BigInt, BigInt),
    current: (BigInt, BigInt),
    settled: bool,
}

fn to_f64(n: &BigInt) -> f64 {
    n.to_f64().unwrap_or(f64::INFINITY)
}

fn walk_convergents(value: &Fraction, max_den: &BigInt, stop_at_double: Option<f64>) -> Walk {
    let mut previous = (BigInt::zero(), BigInt::one());
    let mut current = (BigInt::one(), BigInt::zero());
    let mut numerator = value.num.clone();
    let mut denominator = value.den.clone();
    while !denominator.is_zero() {
        let term = &numerator / &denominator;
        let next = (
            &previous.0 + &term * &current.0,
            &previous.1 + &term * &current.1,
        );
        if &next.1 > max_den {
            return Walk {
                previous,
                current,
                settled: false,
            };
        }
        previous = current;
        current = next;
        let rest = &numerator - &term * &denominator;
        numerator = denominator;
        denominator = rest;
        if let Some(stop) = stop_at_double
            && to_f64(&current.0) / to_f64(&current.1) == stop
        {
            return Walk {
                previous,
                current,
                settled: true,
            };
        }
    }
    Walk {
        previous,
        current,
        settled: true,
    }
}

fn nearer_bound(value: &Fraction, walk: Walk, max_den: &BigInt) -> Fraction {
    let (previous, current) = (walk.previous, walk.current);
    let steps = (max_den - &previous.1) / &current.1;
    let semi = Fraction::new(
        &previous.0 + &steps * &current.0,
        &previous.1 + &steps * &current.1,
    );
    let convergent = Fraction::new(current.0, current.1);
    let semi_error = semi.sub(value).abs();
    let convergent_error = convergent.sub(value).abs();
    if convergent_error.cmp(&semi_error) != Ordering::Greater {
        convergent
    } else {
        semi
    }
}

fn bounded(value: &Fraction, max_den: &BigInt, stop_at_double: Option<f64>) -> Fraction {
    if &value.den <= max_den && stop_at_double.is_none() {
        return value.clone();
    }
    let walk = walk_convergents(value, max_den, stop_at_double);
    if walk.settled {
        return Fraction::new(walk.current.0, walk.current.1);
    }
    nearer_bound(value, walk, max_den)
}

pub fn nearest_fraction(value: f64, max_den: i64) -> Fraction {
    assert!(
        value.is_finite() && value >= 0.0,
        "nearest_fraction: value must be finite and >= 0"
    );
    bounded(&dyadic(value), &BigInt::from(max_den), Some(value))
}

/// The fraction nearest a non-negative `value` whose denominator is at most `max_den`; `value`
/// itself when its denominator already fits.
pub fn nearest_fraction_of(value: &Fraction, max_den: i64) -> Fraction {
    assert!(
        !value.num.is_negative(),
        "nearest_fraction_of: value must be >= 0"
    );
    bounded(value, &BigInt::from(max_den), None)
}

pub fn exact_speed(value: f64) -> Fraction {
    assert!(
        value.is_finite() && value > 0.0,
        "exact_speed: speed must be finite and > 0, got {value}"
    );
    nearest_fraction(value, MAX_SPEED_DENOMINATOR)
}

pub fn to_rate(value: f64) -> Rate {
    const KNOWN: [(i64, i64); 12] = [
        (24000, 1001),
        (24, 1),
        (25, 1),
        (30000, 1001),
        (30, 1),
        (50, 1),
        (60000, 1001),
        (60, 1),
        (120, 1),
        (240, 1),
        (48000, 1001),
        (120000, 1001),
    ];
    const NAMES: [(f64, i64, i64); 5] = [
        (23.976, 24000, 1001),
        (29.97, 30000, 1001),
        (47.952, 48000, 1001),
        (59.94, 60000, 1001),
        (119.88, 120000, 1001),
    ];
    for (num, den) in KNOWN {
        let exact = num as f64 / den as f64;
        if (value - exact).abs() <= 1e-12 * exact {
            return Rate::new(num, den);
        }
    }
    for (name, num, den) in NAMES {
        if value == name {
            return Rate::new(num, den);
        }
    }
    Rate::new((value * 1e6).round() as i64, 1_000_000).normalized()
}

pub fn timeline_to_source_frames(
    frames: f64,
    speed: f64,
    timeline_fps: f64,
    source_fps: f64,
) -> f64 {
    let valid = |fps: f64| fps.is_finite() && fps > 0.0;
    let timeline = if valid(timeline_fps) {
        timeline_fps
    } else {
        30.0
    };
    let source = if valid(source_fps) {
        source_fps
    } else {
        timeline
    };
    let (project, source) = (to_rate(timeline), to_rate(source));
    if speed == 1.0 && project.num * source.den == source.num * project.den {
        return frames;
    }
    let scaled = (frames * speed * source.num as f64 * project.den as f64)
        / (source.den as f64 * project.num as f64);
    if scaled < 0.0 {
        -(-scaled).floor()
    } else {
        scaled.floor()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_and_ceilings_go_the_right_way_for_negatives() {
        assert_eq!(Fraction::new(-7, 2).floor(), BigInt::from(-4));
        assert_eq!(Fraction::new(-7, 2).ceil(), BigInt::from(-3));
        assert_eq!(Fraction::new(7, 2).floor(), BigInt::from(3));
        assert_eq!(Fraction::new(6, 2).ceil(), BigInt::from(3));
    }

    #[test]
    fn a_hundredth_reads_back_as_itself() {
        assert_eq!(exact_speed(0.29), Fraction::new(29, 100));
        assert_eq!(exact_speed(0.45), Fraction::new(9, 20));
        assert_eq!(exact_speed(1.0 / 3.0), Fraction::new(1, 3));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn rate_normalized_never_divides_by_zero_or_overflows_for_reasonable_rates() {
        let num: i64 = kani::any();
        let den: i64 = kani::any();
        kani::assume(num > i64::MIN && den > i64::MIN);
        let norm = Rate::new(num, den).normalized();
        assert!(norm.den != 0);
    }

    #[kani::proof]
    fn timeline_to_source_frames_never_panics() {
        let frames: f64 = kani::any();
        let speed: f64 = kani::any();
        let tl_fps: f64 = kani::any();
        let src_fps: f64 = kani::any();
        kani::assume(frames.is_finite() && frames.abs() <= 1e7);
        kani::assume(speed.is_finite() && speed >= 0.0 && speed <= 100.0);
        kani::assume(!tl_fps.is_nan() && !src_fps.is_nan());
        let _ = timeline_to_source_frames(frames, speed, tl_fps, src_fps);
    }
}
