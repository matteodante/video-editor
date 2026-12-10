//! Builtin functions: the JavaScript globals, `Math`, string, number and array methods, and the
//! After Effects math (interpolation, vectors, colour, time conversion). The ones that read the
//! project (layers, properties, random, wiggle, loops) are in `ae.rs`.

use super::ast::{Atom, Builtin, MathFn, Span};
use super::eval::{Args, Eval, R, range_error, to_number, truthy, type_error, zip_padded};
use super::js_max;
use super::value::*;

/// Mirrors [`js_max`] for `Math.min` (`NaN` wins, `-0` beats `+0`).
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

/// JavaScript's `Math.round`: halves round up.
fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// JavaScript's `Number.prototype.toFixed` for `|x| < 1e21`: the exact decimal value rounded to
/// `digits` places, an exact tie rounding away from zero (Rust's formatter rounds ties to even).
fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() || x.abs() >= 1e21 {
        return number_to_string(x);
    }
    if x < 0.0 {
        // `(-0.0001).toFixed(2)` is "-0.00"; only `-0` itself loses its sign.
        return format!("-{}", to_fixed(-x, digits));
    }
    // `x = m * 2^-k` with `m` odd has exactly `k` decimal places, the last one a 5, so it is a
    // tie at `digits` places exactly when `k == digits + 1`.
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i64;
    let mut mantissa = bits & ((1u64 << 52) - 1);
    let mut shift = if exponent == 0 {
        1074
    } else {
        mantissa |= 1u64 << 52;
        1075 - exponent
    };
    if mantissa != 0 {
        shift -= i64::from(mantissa.trailing_zeros());
    }
    if shift == digits as i64 + 1 {
        let exact = format!("{:.*}", digits + 1, x);
        let mut chars: Vec<u8> = exact.into_bytes();
        chars.pop();
        if chars.last() == Some(&b'.') {
            chars.pop();
        }
        // Add one unit in the last place, carrying.
        let mut i = chars.len();
        loop {
            if i == 0 {
                chars.insert(0, b'1');
                break;
            }
            i -= 1;
            match chars.get_mut(i) {
                Some(b'.') => continue,
                Some(d) if *d == b'9' => *d = b'0',
                Some(d) => {
                    *d += 1;
                    break;
                }
                None => break,
            }
        }
        return String::from_utf8(chars).unwrap_or_default();
    }
    format!("{:.*}", digits, x)
}

fn radix_string(x: f64, radix: u32) -> String {
    if !x.is_finite() {
        return number_to_string(x);
    }
    let negative = x < 0.0;
    let mut int = x.abs().trunc();
    let mut frac = x.abs() - int;
    let digit = |d: u32| char::from_digit(d, radix).unwrap_or('0');
    let mut digits = Vec::new();
    if int == 0.0 {
        digits.push('0');
    }
    while int >= 1.0 && digits.len() < 1100 {
        let d = int % f64::from(radix);
        digits.push(digit(d as u32));
        int = ((int - d) / f64::from(radix)).trunc();
    }
    if negative {
        digits.push('-');
    }
    digits.reverse();
    let mut out: String = digits.into_iter().collect();
    if frac > 0.0 {
        out.push('.');
        let mut n = 0;
        while frac > 0.0 && n < 52 {
            frac *= f64::from(radix);
            let d = frac.trunc();
            out.push(digit(d as u32));
            frac -= d;
            n += 1;
        }
    }
    out
}

/// A relative UTF-16 position (`slice`, `substr`): negative counts from the end.
fn relative(v: Option<f64>, len: usize, default: usize) -> usize {
    match v {
        None => default,
        Some(x) if x.is_nan() => 0,
        Some(x) if x < 0.0 => (len as f64 + x.trunc()).max(0.0) as usize,
        Some(x) => x.trunc().min(len as f64) as usize,
    }
}

/// An absolute UTF-16 position clamped to `0..=len` (`substring`, `indexOf`).
fn clamped(v: Option<f64>, len: usize, default: usize) -> usize {
    match v {
        None => default,
        Some(x) if x.is_nan() => 0,
        Some(x) => x.trunc().clamp(0.0, len as f64) as usize,
    }
}

fn find_units(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(hay.len()));
    }
    occurrences(hay.get(from..)?, needle)
        .next()
        .map(|i| i + from)
}

fn rfind_units(hay: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    let last = hay.len().checked_sub(needle.len())?;
    if needle.is_empty() {
        return Some(from.min(last));
    }
    occurrences(hay.get(..from.min(last) + needle.len())?, needle).last()
}

/// The start of every occurrence of a non-empty `needle` in `hay`, in order, in linear time
/// (Knuth-Morris-Pratt). Trying every position instead costs `hay.len() * needle.len()` when a
/// long needle almost matches everywhere.
fn occurrences<'a>(hay: &'a [u16], needle: &'a [u16]) -> impl Iterator<Item = usize> + 'a {
    // border[i]: the length of the longest proper prefix of `needle[..=i]` that ends it too.
    let mut border = vec![0; needle.len()];
    let mut k = 0;
    for (i, &c) in needle.iter().enumerate().skip(1) {
        while k > 0 && needle.get(k) != Some(&c) {
            k = border.get(k - 1).copied().unwrap_or(0);
        }
        if needle.get(k) == Some(&c) {
            k += 1;
        }
        if let Some(b) = border.get_mut(i) {
            *b = k;
        }
    }
    let mut q = 0;
    hay.iter().enumerate().filter_map(move |(i, &c)| {
        while q > 0 && needle.get(q) != Some(&c) {
            q = border.get(q - 1).copied().unwrap_or(0);
        }
        if needle.get(q) == Some(&c) {
            q += 1;
        }
        if q < needle.len() {
            return None;
        }
        q = q
            .checked_sub(1)
            .and_then(|j| border.get(j))
            .copied()
            .unwrap_or(0);
        (i + 1).checked_sub(needle.len())
    })
}

fn rgb_to_hsl(c: &[f64]) -> [f64; 4] {
    let get = |i: usize, d: f64| c.get(i).copied().unwrap_or(d);
    let (r, g, b, a) = (get(0, 0.0), get(1, 0.0), get(2, 0.0), get(3, 1.0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return [0.0, 0.0, l, a];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, s, l, a]
}

fn hsl_to_rgb(c: &[f64]) -> [f64; 4] {
    let get = |i: usize, d: f64| c.get(i).copied().unwrap_or(d);
    let (h, s, l, a) = (get(0, 0.0), get(1, 0.0), get(2, 0.0), get(3, 1.0));
    if s == 0.0 {
        return [l, l, l, a];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |t: f64| {
        let t = t - t.floor();
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0), a]
}

fn hex_to_rgb(text: &str) -> Option<[f64; 4]> {
    let t = text.trim();
    let t = t
        .strip_prefix('#')
        .or_else(|| t.strip_prefix("0x"))
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    let digits: Vec<u32> = t.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let pair = |i: usize| -> Option<f64> {
        Some(f64::from(digits.get(i)? * 16 + digits.get(i + 1)?) / 255.0)
    };
    let single = |i: usize| -> Option<f64> { Some(f64::from(digits.get(i)? * 17) / 255.0) };
    match digits.len() {
        3 => Some([single(0)?, single(1)?, single(2)?, 1.0]),
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 1.0]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

/// A number argument as a vector (`[x]` for a number).
pub(super) enum Vector {
    Num(f64),
    Arr(Vec<f64>),
}

impl Vector {
    pub fn comps(&self) -> &[f64] {
        match self {
            Vector::Num(x) => std::slice::from_ref(x),
            Vector::Arr(v) => v,
        }
    }
}

impl<'s> Eval<'s, '_> {
    pub fn call_builtin(&mut self, b: Builtin, mut args: Args<'s>, span: Span) -> R<'s, Value<'s>> {
        self.prim_args(&mut args, span)?;
        let num = |ev: &Self, i: usize| to_number(&ev.heap, args.get(i));
        use Builtin as B;
        Ok(match b {
            B::Number => Value::Num(if args.len() == 0 { 0.0 } else { num(self, 0) }),
            B::String => {
                if args.len() == 0 {
                    return Ok(Value::lit(""));
                }
                let s = self.stringify(args.get(0), span)?;
                self.alloc_str(s, span)?
            }
            B::Boolean => Value::Bool(truthy(&self.heap, args.get(0))),
            B::Error => {
                let message = match args.opt(0) {
                    Some(v) => {
                        let s = self.stringify(v, span)?;
                        self.alloc_str(s, span)?
                    }
                    None => Value::lit(""),
                };
                self.alloc_object(
                    vec![
                        (Str::Lit("name"), Value::lit("Error")),
                        (Str::Lit("message"), message),
                    ],
                    span,
                )?
            }
            B::ParseInt => {
                let s = self.stringify(args.get(0), span)?;
                let radix = args.opt(1).map(|v| to_number(&self.heap, v));
                Value::Num(parse_int(&s, radix))
            }
            B::ParseFloat => {
                let s = self.stringify(args.get(0), span)?;
                Value::Num(parse_float(&s))
            }
            B::IsNaN => Value::Bool(num(self, 0).is_nan()),
            B::IsFinite => Value::Bool(num(self, 0).is_finite()),
            B::IsArray => Value::Bool(matches!(args.get(0), Value::Array(_))),
            B::Keys => self.object_keys(args.get(0), span)?,
            B::Math(f) => self.math(f, &args),
            B::Linear | B::Ease | B::EaseIn | B::EaseOut => self.interpolate(b, &args, span)?,
            B::Add | B::Sub => {
                let x = self.vector(args.get(0), span)?;
                let y = self.vector(args.get(1), span)?;
                let f = if b == B::Add {
                    |p: f64, q: f64| p + q
                } else {
                    |p: f64, q: f64| p - q
                };
                match (x, y) {
                    (Vector::Num(p), Vector::Num(q)) => Value::Num(f(p, q)),
                    (x, y) => self.alloc_nums(&zip_padded(x.comps(), y.comps(), f), span)?,
                }
            }
            B::Mul | B::Div => {
                let x = self.vector(args.get(0), span)?;
                let k = num(self, 1);
                let f = |v: f64| if b == B::Mul { v * k } else { v / k };
                match x {
                    Vector::Num(p) => Value::Num(f(p)),
                    Vector::Arr(v) => {
                        let out: Vec<f64> = v.iter().map(|&c| f(c)).collect();
                        self.alloc_nums(&out, span)?
                    }
                }
            }
            B::Clamp => self.clamp(&args, span)?,
            B::Dot => {
                let x = self.vector(args.get(0), span)?;
                let y = self.vector(args.get(1), span)?;
                Value::Num(zip_padded(x.comps(), y.comps(), |p, q| p * q).iter().sum())
            }
            B::Cross => {
                let x = self.vector(args.get(0), span)?;
                let y = self.vector(args.get(1), span)?;
                let c = |v: &Vector, i: usize| v.comps().get(i).copied().unwrap_or(0.0);
                let (a0, a1, a2) = (c(&x, 0), c(&x, 1), c(&x, 2));
                let (b0, b1, b2) = (c(&y, 0), c(&y, 1), c(&y, 2));
                self.alloc_nums(
                    &[a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0],
                    span,
                )?
            }
            B::Normalize => {
                let x = self.vector(args.get(0), span)?;
                let len = x.comps().iter().map(|v| v * v).sum::<f64>().sqrt();
                let scale = |v: f64| if len > 0.0 { v / len } else { v };
                match x {
                    Vector::Num(p) => Value::Num(scale(p)),
                    Vector::Arr(v) => {
                        let out: Vec<f64> = v.iter().map(|&c| scale(c)).collect();
                        self.alloc_nums(&out, span)?
                    }
                }
            }
            B::Length => {
                let x = self.vector(args.get(0), span)?;
                let d = match args.opt(1) {
                    Some(v) => {
                        let y = self.vector(v, span)?;
                        zip_padded(x.comps(), y.comps(), |p, q| p - q)
                    }
                    None => x.comps().to_vec(),
                };
                Value::Num(d.iter().map(|v| v * v).sum::<f64>().sqrt())
            }
            B::LookAt => {
                let from = self.vector(args.get(0), span)?;
                let at = self.vector(args.get(1), span)?;
                let d = zip_padded(at.comps(), from.comps(), |p, q| p - q);
                let c = |i: usize| d.get(i).copied().unwrap_or(0.0);
                let (dx, dy, dz) = (c(0), c(1), c(2));
                let pitch = -dy.atan2((dx * dx + dz * dz).sqrt()).to_degrees();
                let yaw = dx.atan2(dz).to_degrees();
                self.alloc_nums(&[pitch, yaw, 0.0], span)?
            }
            B::DegreesToRadians => Value::Num(num(self, 0) * std::f64::consts::PI / 180.0),
            B::RadiansToDegrees => Value::Num(num(self, 0) * 180.0 / std::f64::consts::PI),
            B::RgbToHsl | B::HslToRgb => {
                let x = self.vector(args.get(0), span)?;
                let out = if b == B::RgbToHsl {
                    rgb_to_hsl(x.comps())
                } else {
                    hsl_to_rgb(x.comps())
                };
                self.alloc_nums(&out, span)?
            }
            B::HexToRgb => {
                let s = self.stringify(args.get(0), span)?;
                let Some(rgba) = hex_to_rgb(&s) else {
                    return Err(type_error(
                        format!("hexToRgb() needs a colour like \"#RRGGBB\", not \"{s}\""),
                        span,
                    ));
                };
                self.alloc_nums(&rgba, span)?
            }
            B::TimeToFrames => {
                let fps = match args.opt(1) {
                    Some(v) => to_number(&self.heap, v),
                    None => self.comp_fps(None, span)?,
                };
                let t = match args.opt(0) {
                    Some(v) => to_number(&self.heap, v),
                    None => self.time(span)?,
                };
                let frames = t * fps;
                Value::Num(if truthy(&self.heap, args.get(2)) {
                    // A duration rounds away from zero.
                    frames.signum() * (frames.abs() - 1e-9).ceil()
                } else {
                    // An absolute time rounds down; the epsilon absorbs `frame / fps * fps`.
                    (frames + 1e-9).floor()
                })
            }
            B::FramesToTime => {
                let fps = match args.opt(1) {
                    Some(v) => to_number(&self.heap, v),
                    None => self.comp_fps(None, span)?,
                };
                Value::Num(num(self, 0) / fps)
            }
            B::TimeToSeconds => Value::Num(match args.opt(0) {
                Some(v) => to_number(&self.heap, v),
                None => self.time(span)?,
            }),
            B::Comp => self.comp_fn(args.get(0), span)?,
            B::Layer => {
                let comp = Value::Comp(self.this_comp());
                self.host_method(comp, Some(Atom::Layer), "layer", &args, span)?
            }
            B::Prop => self.prop_fn(&args, span)?,
            B::SeedRandom => {
                self.rand.seed = num(self, 0);
                self.rand.timeless = truthy(&self.heap, args.get(1));
                self.rand.counter = 0;
                Value::Undefined
            }
            B::Random => self.random(&args, false, span)?,
            B::GaussRandom => self.random(&args, true, span)?,
            B::Noise => {
                let x = self.vector(args.get(0), span)?;
                let c = |i: usize, d: f64| x.comps().get(i).copied().unwrap_or(d);
                Value::Num(super::noise::noise3d([c(0, 0.0), c(1, 0.5), c(2, 0.5)]))
            }
            B::PosterizeTime => {
                self.posterize = Some(num(self, 0));
                self.cache.value = None;
                Value::Undefined
            }
        })
    }

    pub(super) fn vector(&mut self, v: Value<'s>, span: Span) -> R<'s, Vector> {
        match v {
            Value::Array(h) => Ok(Vector::Arr(self.numbers(h, span)?)),
            Value::Num(x) => Ok(Vector::Num(x)),
            Value::Bool(_) | Value::Null => Ok(Vector::Num(to_number(&self.heap, v))),
            other => Err(type_error(
                format!(
                    "expected a number or an array of numbers, not {}",
                    other.type_of()
                ),
                span,
            )),
        }
    }

    fn object_keys(&mut self, v: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let keys: Vec<Value<'s>> = match v {
            Value::Object(h) => self
                .heap
                .object(h)
                .iter()
                .map(|(k, _)| Value::Str(*k))
                .collect(),
            Value::Array(h) => {
                let n = self.heap.array(h).len();
                let mut out = Vec::with_capacity(n);
                for i in 0..n {
                    out.push(self.alloc_str(i.to_string(), span)?);
                }
                out
            }
            Value::Undefined | Value::Uninit | Value::Null => {
                return Err(type_error(
                    "Cannot convert undefined or null to object",
                    span,
                ));
            }
            _ => Vec::new(),
        };
        self.alloc_array(keys, span)
    }

    fn math(&mut self, f: MathFn, args: &Args<'s>) -> Value<'s> {
        let n = |i: usize| to_number(&self.heap, args.get(i));
        let x = n(0);
        Value::Num(match f {
            MathFn::Abs => x.abs(),
            MathFn::Acos => x.acos(),
            MathFn::Asin => x.asin(),
            MathFn::Atan => x.atan(),
            MathFn::Atan2 => x.atan2(n(1)),
            MathFn::Ceil => x.ceil(),
            MathFn::Cos => x.cos(),
            MathFn::Exp => x.exp(),
            MathFn::Floor => x.floor(),
            MathFn::Log => x.ln(),
            MathFn::Log10 => x.log10(),
            MathFn::Log2 => x.log2(),
            MathFn::Max => (0..args.len()).fold(f64::NEG_INFINITY, |m, i| js_max(m, n(i))),
            MathFn::Min => (0..args.len()).fold(f64::INFINITY, |m, i| js_min(m, n(i))),
            MathFn::Pow => js_pow(x, n(1)),
            MathFn::Round => js_round(x),
            MathFn::Sign => {
                if x.is_nan() || x == 0.0 {
                    x
                } else {
                    x.signum()
                }
            }
            MathFn::Sin => x.sin(),
            MathFn::Sqrt => x.sqrt(),
            MathFn::Tan => x.tan(),
            MathFn::Trunc => x.trunc(),
            MathFn::Hypot => {
                let values: Vec<f64> = (0..args.len()).map(n).collect();
                if values.iter().any(|v| v.is_infinite()) {
                    f64::INFINITY
                } else {
                    values.iter().fold(0.0, |acc: f64, v| acc.hypot(*v))
                }
            }
            MathFn::Cbrt => x.cbrt(),
        })
    }

    /// `linear`, `ease`, `easeIn`, `easeOut` with `(t, tMin, tMax, v1, v2)` or `(t, v1, v2)`.
    fn interpolate(&mut self, b: Builtin, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let n = |ev: &Self, i: usize| to_number(&ev.heap, args.get(i));
        let (t, t_min, t_max, v1, v2) = match args.len() {
            0..=2 => {
                return Err(type_error(
                    "interpolation needs (t, tMin, tMax, value1, value2) or (t, value1, value2)",
                    span,
                ));
            }
            3 | 4 => (n(self, 0), 0.0, 1.0, args.get(1), args.get(2)),
            _ => (n(self, 0), n(self, 1), n(self, 2), args.get(3), args.get(4)),
        };
        let u = if t_max == t_min {
            if t < t_min { 0.0 } else { 1.0 }
        } else {
            ((t - t_min) / (t_max - t_min)).clamp(0.0, 1.0)
        };
        let u = match b {
            Builtin::Ease => u * u * (3.0 - 2.0 * u),
            Builtin::EaseIn => u * u * (2.0 - u),
            Builtin::EaseOut => u * (1.0 + u - u * u),
            _ => u,
        };
        match (v1, v2) {
            (Value::Array(x), Value::Array(y)) => {
                let (x, y) = (self.numbers(x, span)?, self.numbers(y, span)?);
                let out = zip_padded(&x, &y, |p, q| p + (q - p) * u);
                self.alloc_nums(&out, span)
            }
            (Value::Array(_), _) | (_, Value::Array(_)) => Err(type_error(
                "interpolation values must both be numbers or both be arrays",
                span,
            )),
            (p, q) => {
                let (p, q) = (to_number(&self.heap, p), to_number(&self.heap, q));
                Ok(Value::Num(p + (q - p) * u))
            }
        }
    }

    fn clamp(&mut self, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let v = self.vector(args.get(0), span)?;
        let lo = self.vector(args.get(1), span)?;
        let hi = self.vector(args.get(2), span)?;
        let limit = |l: &Vector, i: usize| match l {
            Vector::Num(x) => Some(*x),
            Vector::Arr(a) => a.get(i).copied(),
        };
        let clamp1 = |x: f64, i: usize| match (limit(&lo, i), limit(&hi, i)) {
            (Some(a), Some(b)) => js_min(js_max(x, a.min(b)), a.max(b)),
            _ => x,
        };
        match &v {
            Vector::Num(x) => Ok(Value::Num(clamp1(*x, 0))),
            Vector::Arr(a) => {
                let out: Vec<f64> = a.iter().enumerate().map(|(i, &x)| clamp1(x, i)).collect();
                self.alloc_nums(&out, span)
            }
        }
    }

    // ---- strings ----

    pub fn string_method(
        &mut self,
        s: Str<'s>,
        atom: Option<Atom>,
        name: &str,
        args: &Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let text = self.heap.text(s).to_owned();
        self.spend(text.len() as u64 / 16, span)?;
        let num = |ev: &Self, i: usize| args.opt(i).map(|v| to_number(&ev.heap, v));
        let Some(atom) = atom else {
            return Err(type_error(format!("{name} is not a function"), span));
        };
        let u = units(&text);
        let len = u.len();
        let string_arg = |ev: &mut Self, i: usize| -> R<'s, String> {
            match args.opt(i) {
                Some(v) => ev.stringify(v, span),
                None => Ok("undefined".to_owned()),
            }
        };
        let out = match atom {
            Atom::ToString => return Ok(Value::Str(s)),
            Atom::ToUpperCase => text.to_uppercase(),
            Atom::ToLowerCase => text.to_lowercase(),
            Atom::Trim => text.trim_matches(is_js_space).to_owned(),
            Atom::Substr => {
                let start = relative(num(self, 0), len, 0);
                let count = match num(self, 1) {
                    None => len,
                    Some(c) if c.is_nan() || c <= 0.0 => 0,
                    Some(c) => c.trunc().min(len as f64) as usize,
                };
                let end = start.saturating_add(count).min(len);
                from_units(u.get(start..end).unwrap_or(&[]))
            }
            Atom::Substring => {
                let a = clamped(num(self, 0), len, 0);
                let b = clamped(num(self, 1), len, len);
                let (a, b) = (a.min(b), a.max(b));
                from_units(u.get(a..b).unwrap_or(&[]))
            }
            Atom::Slice => {
                let a = relative(num(self, 0), len, 0);
                let b = relative(num(self, 1), len, len);
                from_units(u.get(a..b.max(a)).unwrap_or(&[]))
            }
            Atom::CharAt => {
                let i = num(self, 0).unwrap_or(0.0);
                if i < 0.0 || i.is_nan() && false {
                    String::new()
                } else {
                    let i = if i.is_nan() { 0 } else { i.trunc() as usize };
                    u.get(i).map(|&c| from_units(&[c])).unwrap_or_default()
                }
            }
            Atom::CharCodeAt => {
                let i = num(self, 0).map_or(0.0, |x| if x.is_nan() { 0.0 } else { x.trunc() });
                if i < 0.0 {
                    return Ok(Value::Num(f64::NAN));
                }
                return Ok(Value::Num(
                    u.get(i as usize).map_or(f64::NAN, |&c| f64::from(c)),
                ));
            }
            Atom::IndexOf
            | Atom::LastIndexOf
            | Atom::Includes
            | Atom::StartsWith
            | Atom::EndsWith => {
                let needle = units(&string_arg(self, 0)?);
                let found = match atom {
                    Atom::IndexOf => find_units(&u, &needle, clamped(num(self, 1), len, 0))
                        .map_or(-1.0, |i| i as f64),
                    Atom::LastIndexOf => {
                        let from = match num(self, 1) {
                            Some(x) if !x.is_nan() => clamped(Some(x), len, len),
                            _ => len,
                        };
                        rfind_units(&u, &needle, from).map_or(-1.0, |i| i as f64)
                    }
                    Atom::Includes => {
                        let hit = find_units(&u, &needle, clamped(num(self, 1), len, 0)).is_some();
                        return Ok(Value::Bool(hit));
                    }
                    Atom::StartsWith => {
                        let at = clamped(num(self, 1), len, 0);
                        let hit = u.get(at..at + needle.len()) == Some(needle.as_slice());
                        return Ok(Value::Bool(hit));
                    }
                    _ => {
                        let end = clamped(num(self, 1), len, len);
                        let hit = end >= needle.len()
                            && u.get(end - needle.len()..end) == Some(needle.as_slice());
                        return Ok(Value::Bool(hit));
                    }
                };
                return Ok(Value::Num(found));
            }
            Atom::Split => {
                return self.split(&text, args, span);
            }
            Atom::Replace => {
                let search = string_arg(self, 0)?;
                let with = string_arg(self, 1)?;
                match text.find(&search) {
                    Some(at) => {
                        self.check_len(len + utf16_len(&with), span)?;
                        let mut out = String::with_capacity(text.len() + with.len());
                        out.push_str(text.get(..at).unwrap_or(""));
                        out.push_str(&with);
                        out.push_str(text.get(at + search.len()..).unwrap_or(""));
                        out
                    }
                    None => return Ok(Value::Str(s)),
                }
            }
            Atom::PadStart | Atom::PadEnd => {
                let target = num(self, 0).unwrap_or(0.0);
                let target = if target.is_nan() { 0.0 } else { target.trunc() };
                if target <= len as f64 {
                    return Ok(Value::Str(s));
                }
                if target > MAX_STRING as f64 {
                    return Err(range_error("Invalid string length", span));
                }
                let filler = match args.opt(1) {
                    Some(v) => units(&self.stringify(v, span)?),
                    None => vec![u16::from(b' ')],
                };
                if filler.is_empty() {
                    return Ok(Value::Str(s));
                }
                let missing = target as usize - len;
                let pad: Vec<u16> = filler.iter().copied().cycle().take(missing).collect();
                if atom == Atom::PadStart {
                    from_units(&[pad.as_slice(), u.as_slice()].concat())
                } else {
                    from_units(&[u.as_slice(), pad.as_slice()].concat())
                }
            }
            Atom::Repeat => {
                let count = num(self, 0).unwrap_or(0.0);
                let count = if count.is_nan() { 0.0 } else { count.trunc() };
                if count < 0.0 || count.is_infinite() {
                    return Err(range_error(
                        format!("Invalid count value: {}", number_to_string(count)),
                        span,
                    ));
                }
                let total = (len as f64) * count;
                if total > MAX_STRING as f64 {
                    return Err(range_error("Invalid string length", span));
                }
                text.repeat(count as usize)
            }
            Atom::Concat => {
                let mut out = text.clone();
                // Counted as the parts come: measuring `out` again for each part is quadratic.
                let mut out_len = len;
                for i in 0..args.len() {
                    let part = self.stringify(args.get(i), span)?;
                    out_len += utf16_len(&part);
                    self.check_len(out_len, span)?;
                    out.push_str(&part);
                }
                out
            }
            _ => return Err(type_error(format!("{name} is not a function"), span)),
        };
        self.alloc_str(out, span)
    }

    fn split(&mut self, text: &str, args: &Args<'s>, span: Span) -> R<'s, Value<'s>> {
        let limit = match args.opt(1) {
            Some(v) => to_uint32(to_number(&self.heap, v)) as usize,
            None => usize::MAX,
        };
        let parts: Vec<String> = match args.opt(0) {
            None => vec![text.to_owned()],
            Some(sep) => {
                let sep = self.stringify(sep, span)?;
                if sep.is_empty() {
                    units(text).iter().map(|&c| from_units(&[c])).collect()
                } else {
                    text.split(sep.as_str()).map(str::to_owned).collect()
                }
            }
        };
        if parts.len() > MAX_ARRAY {
            return Err(range_error("Invalid array length", span));
        }
        let mut out = Vec::with_capacity(parts.len().min(limit));
        for p in parts.into_iter().take(limit) {
            out.push(self.alloc_str(p, span)?);
        }
        self.alloc_array(out, span)
    }

    pub fn number_method(
        &mut self,
        x: f64,
        atom: Option<Atom>,
        name: &str,
        args: &Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match atom {
            Some(Atom::ToFixed) => {
                let digits = args.opt(0).map_or(0.0, |v| to_number(&self.heap, v));
                let digits = if digits.is_nan() { 0.0 } else { digits.trunc() };
                if !(0.0..=20.0).contains(&digits) {
                    return Err(range_error(
                        "toFixed() digits argument must be between 0 and 20",
                        span,
                    ));
                }
                let s = to_fixed(x, digits as usize);
                self.alloc_str(s, span)
            }
            Some(Atom::ToString) => {
                let radix = args.opt(0).map_or(10.0, |v| to_number(&self.heap, v));
                if !(2.0..=36.0).contains(&radix) || radix.fract() != 0.0 {
                    return Err(range_error(
                        "toString() radix must be between 2 and 36",
                        span,
                    ));
                }
                let s = if radix == 10.0 {
                    number_to_string(x)
                } else {
                    radix_string(x, radix as u32)
                };
                self.alloc_str(s, span)
            }
            _ => Err(type_error(format!("{name} is not a function"), span)),
        }
    }

    // ---- arrays ----

    fn callable(&self, f: Value<'s>, name: &str, span: Span) -> R<'s, Value<'s>> {
        match f {
            Value::Function(_) | Value::Builtin(_) => Ok(f),
            other => Err(type_error(
                format!("{} is not a function (in {name})", other.type_of()),
                span,
            )),
        }
    }

    fn call3(
        &mut self,
        f: Value<'s>,
        a: Value<'s>,
        i: usize,
        h: u32,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let mut args = Args::new();
        args.push(a);
        args.push(Value::Num(i as f64));
        args.push(Value::Array(h));
        self.call_value(f, args, span)
    }

    pub fn array_method(
        &mut self,
        h: u32,
        atom: Option<Atom>,
        name: &str,
        mut args: Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        self.prim_args(&mut args, span)?;
        let Some(atom) = atom else {
            return Err(type_error(format!("{name} is not a function"), span));
        };
        let len = self.heap.array(h).len();
        let num = |ev: &Self, i: usize| args.opt(i).map(|v| to_number(&ev.heap, v));
        match atom {
            Atom::Push => {
                if len + args.len() > MAX_ARRAY {
                    return Err(range_error("Invalid array length", span));
                }
                self.spend(args.len() as u64, span)?;
                if let Some(a) = self.heap.array_mut(h) {
                    a.extend_from_slice(args.as_slice());
                }
                Ok(Value::Num(self.heap.array(h).len() as f64))
            }
            Atom::Pop => Ok(self
                .heap
                .array_mut(h)
                .and_then(Vec::pop)
                .unwrap_or(Value::Undefined)),
            Atom::Shift => {
                self.spend(len as u64, span)?;
                Ok(match self.heap.array_mut(h) {
                    Some(a) if !a.is_empty() => a.remove(0),
                    _ => Value::Undefined,
                })
            }
            Atom::Unshift => {
                if len + args.len() > MAX_ARRAY {
                    return Err(range_error("Invalid array length", span));
                }
                self.spend((len + args.len()) as u64, span)?;
                if let Some(a) = self.heap.array_mut(h) {
                    a.splice(0..0, args.as_slice().iter().copied());
                }
                Ok(Value::Num(self.heap.array(h).len() as f64))
            }
            Atom::Slice => {
                let a = relative(num(self, 0), len, 0);
                let b = relative(num(self, 1), len, len);
                let items = self.heap.array(h).get(a..b.max(a)).unwrap_or(&[]).to_vec();
                self.alloc_array(items, span)
            }
            Atom::Concat => {
                let mut items = self.heap.array(h).to_vec();
                for v in args.as_slice() {
                    match v {
                        Value::Array(o) => items.extend_from_slice(self.heap.array(*o)),
                        other => items.push(*other),
                    }
                    if items.len() > MAX_ARRAY {
                        return Err(range_error("Invalid array length", span));
                    }
                }
                self.alloc_array(items, span)
            }
            Atom::Join | Atom::ToString => {
                let sep = match args.opt(0) {
                    Some(v) if atom == Atom::Join => self.stringify(v, span)?,
                    _ => ",".to_owned(),
                };
                let mut out = String::new();
                for i in 0..len {
                    if i > 0 {
                        out.push_str(&sep);
                    }
                    let item = self
                        .heap
                        .array(h)
                        .get(i)
                        .copied()
                        .unwrap_or(Value::Undefined);
                    if !matches!(item, Value::Undefined | Value::Null | Value::Uninit) {
                        let s = self.stringify(item, span)?;
                        out.push_str(&s);
                    }
                    self.check_len(out.len() / 2, span)?;
                }
                self.alloc_str(out, span)
            }
            Atom::IndexOf | Atom::Includes => {
                let target = args.get(0);
                let from = clamped(num(self, 1), len, 0);
                // Strings as long as a string target compare byte by byte.
                let compared = match target {
                    Value::Str(t) => {
                        let n = self.heap.text(t).len();
                        let same = |v: &&Value<'s>| matches!(v, Value::Str(s) if self.heap.text(*s).len() == n);
                        self.heap
                            .array(h)
                            .iter()
                            .filter(same)
                            .count()
                            .saturating_mul(n)
                    }
                    _ => 0,
                };
                self.spend(len as u64 + compared as u64 / 16, span)?;
                let same_value_zero = atom == Atom::Includes;
                let found = self.heap.array(h).iter().enumerate().skip(from).find(|(_, v)| {
                    self.strict_eq(**v, target)
                        || (same_value_zero
                            && matches!((v, target), (Value::Num(a), Value::Num(b)) if a.is_nan() && b.is_nan()))
                });
                Ok(if atom == Atom::Includes {
                    Value::Bool(found.is_some())
                } else {
                    Value::Num(found.map_or(-1.0, |(i, _)| i as f64))
                })
            }
            Atom::Reverse => {
                self.spend(len as u64, span)?;
                if let Some(a) = self.heap.array_mut(h) {
                    a.reverse();
                }
                Ok(Value::Array(h))
            }
            Atom::Map
            | Atom::Filter
            | Atom::ForEach
            | Atom::SomeOf
            | Atom::Every
            | Atom::Find
            | Atom::FindIndex => {
                let f = self.callable(args.get(0), name, span)?;
                let mut out = Vec::new();
                for i in 0..len {
                    let Some(item) = self.heap.array(h).get(i).copied() else {
                        break;
                    };
                    let r = self.call3(f, item, i, h, span)?;
                    let r = self.prim(r, span)?;
                    match atom {
                        Atom::Map => out.push(r),
                        Atom::Filter if truthy(&self.heap, r) => out.push(item),
                        Atom::SomeOf if truthy(&self.heap, r) => return Ok(Value::Bool(true)),
                        Atom::Every if !truthy(&self.heap, r) => return Ok(Value::Bool(false)),
                        Atom::Find if truthy(&self.heap, r) => return Ok(item),
                        Atom::FindIndex if truthy(&self.heap, r) => {
                            return Ok(Value::Num(i as f64));
                        }
                        _ => {}
                    }
                }
                match atom {
                    Atom::Map | Atom::Filter => self.alloc_array(out, span),
                    Atom::SomeOf => Ok(Value::Bool(false)),
                    Atom::Every => Ok(Value::Bool(true)),
                    Atom::FindIndex => Ok(Value::Num(-1.0)),
                    _ => Ok(Value::Undefined),
                }
            }
            Atom::Reduce => {
                let f = self.callable(args.get(0), name, span)?;
                let mut start = 0;
                let mut acc = match args.as_slice().get(1) {
                    Some(v) => *v,
                    None => {
                        let Some(first) = self.heap.array(h).first().copied() else {
                            return Err(type_error(
                                "Reduce of empty array with no initial value",
                                span,
                            ));
                        };
                        start = 1;
                        first
                    }
                };
                for i in start..len {
                    let Some(item) = self.heap.array(h).get(i).copied() else {
                        break;
                    };
                    let mut a = Args::new();
                    a.push(acc);
                    a.push(item);
                    a.push(Value::Num(i as f64));
                    a.push(Value::Array(h));
                    acc = self.call_value(f, a, span)?;
                }
                Ok(acc)
            }
            Atom::Sort => {
                let cmp = match args.opt(0) {
                    Some(f) => Some(self.callable(f, name, span)?),
                    None => None,
                };
                let items = self.heap.array(h).to_vec();
                let sorted = self.merge_sort(items, cmp, span)?;
                if let Some(a) = self.heap.array_mut(h) {
                    *a = sorted;
                }
                Ok(Value::Array(h))
            }
            _ => Err(type_error(format!("{name} is not a function"), span)),
        }
    }

    /// Whether `a` may stay before `b` (stable sort): the comparator's result is not positive.
    fn in_order(
        &mut self,
        a: Value<'s>,
        b: Value<'s>,
        cmp: Option<Value<'s>>,
        span: Span,
    ) -> R<'s, bool> {
        self.spend(1, span)?;
        match (a, b) {
            (Value::Undefined, _) => return Ok(matches!(b, Value::Undefined)),
            (_, Value::Undefined) => return Ok(true),
            _ => {}
        }
        if let Some(f) = cmp {
            let mut args = Args::new();
            args.push(a);
            args.push(b);
            let r = self.call_value(f, args, span)?;
            let r = self.prim(r, span)?;
            self.read_str(r, span)?;
            let r = to_number(&self.heap, r);
            return Ok(r.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater));
        }
        if let (Value::Num(x), Value::Num(y)) = (a, b) {
            return Ok(x.partial_cmp(&y) != Some(std::cmp::Ordering::Greater));
        }
        let x = self.stringify(a, span)?;
        let y = self.stringify(b, span)?;
        Ok(compare_strings(&x, &y) != std::cmp::Ordering::Greater)
    }

    /// Bottom-up stable merge sort; a comparator that errors stops it, one that is inconsistent
    /// gives some order (never a panic).
    fn merge_sort(
        &mut self,
        mut items: Vec<Value<'s>>,
        cmp: Option<Value<'s>>,
        span: Span,
    ) -> R<'s, Vec<Value<'s>>> {
        let n = items.len();
        let mut buf = items.clone();
        let mut width = 1;
        while width < n {
            let mut start = 0;
            while start < n {
                let mid = (start + width).min(n);
                let end = (start + 2 * width).min(n);
                let (mut i, mut j, mut k) = (start, mid, start);
                while k < end {
                    let take_left = if i >= mid {
                        false
                    } else if j >= end {
                        true
                    } else {
                        let (Some(&a), Some(&b)) = (items.get(i), items.get(j)) else {
                            break;
                        };
                        self.in_order(a, b, cmp, span)?
                    };
                    let src = if take_left { i } else { j };
                    if let (Some(slot), Some(&v)) = (buf.get_mut(k), items.get(src)) {
                        *slot = v;
                    }
                    if take_left {
                        i += 1;
                    } else {
                        j += 1;
                    }
                    k += 1;
                }
                start = end;
            }
            std::mem::swap(&mut items, &mut buf);
            width *= 2;
        }
        Ok(items)
    }
}
