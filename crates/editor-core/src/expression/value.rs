//! Runtime values. Everything an evaluation allocates lives in one [`Heap`] owned by that
//! evaluation, and values refer to it by `u32` handle, so values are `Copy`, arrays and objects
//! alias like JavaScript's (`function f(a) { a.push(1) }` changes the caller's array), cycles
//! cannot leak and nothing is dropped recursively. The heap is freed when the evaluation ends;
//! the operation budget bounds how much one evaluation can allocate.

use std::rc::Rc;

use editor_types::property::PropertyId;

use super::ast::{Builtin, FunctionDef, Ns};
use super::{EffectInfo, LayerRef};

/// The longest array an expression may build.
pub(super) const MAX_ARRAY: usize = 1 << 20;
/// The longest string an expression may build, in UTF-16 units.
pub(super) const MAX_STRING: usize = 1 << 20;

#[derive(Clone, Copy, Debug)]
pub(super) enum Str<'s> {
    /// A literal of the program or a fixed name.
    Lit(&'s str),
    Heap(u32),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Value<'s> {
    /// A `let`, `const` or undeclared variable before its first assignment. Never escapes a
    /// variable read.
    Uninit,
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Str<'s>),
    Array(u32),
    Object(u32),
    Function(u32),
    Builtin(Builtin),
    Ns(Ns),
    Layer(u32),
    Comp(u32),
    Property(u32),
    Effect(u32),
    /// `layer.transform` or `layer.text`, on the layer with that handle.
    Group(Group, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    Transform,
    Text,
}

impl<'s> Value<'s> {
    pub fn lit(text: &'s str) -> Value<'s> {
        Value::Str(Str::Lit(text))
    }

    pub fn type_of(self) -> &'static str {
        match self {
            Value::Uninit | Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Function(_) | Value::Builtin(_) | Value::Effect(_) => "function",
            Value::Null
            | Value::Array(_)
            | Value::Object(_)
            | Value::Ns(_)
            | Value::Layer(_)
            | Value::Comp(_)
            | Value::Property(_)
            | Value::Group(..) => "object",
        }
    }
}

#[derive(Debug)]
pub(super) struct Closure<'s> {
    pub def: &'s FunctionDef,
    pub env: u32,
}

#[derive(Debug)]
pub(super) struct Frame<'s> {
    pub slots: Vec<Value<'s>>,
    pub parent: Option<u32>,
    /// A closure holds this frame, so it outlives the call that made it.
    pub captured: bool,
}

#[derive(Clone, Debug)]
pub(super) struct PropRef {
    pub layer: LayerRef,
    pub id: PropertyId,
}

#[derive(Clone, Debug)]
pub(super) struct EffectObj {
    pub layer: LayerRef,
    pub info: EffectInfo,
}

#[derive(Debug, Default)]
pub(super) struct Heap<'s> {
    pub arrays: Vec<Vec<Value<'s>>>,
    pub objects: Vec<Vec<(Str<'s>, Value<'s>)>>,
    pub strings: Vec<Box<str>>,
    pub closures: Vec<Closure<'s>>,
    pub frames: Vec<Frame<'s>>,
    pub free_frames: Vec<u32>,
    pub layers: Vec<LayerRef>,
    pub comps: Vec<Option<Rc<str>>>,
    pub props: Vec<PropRef>,
    pub effects: Vec<EffectObj>,
}

/// The handle of the next element of a table. The operation budget keeps every table far below
/// `u32::MAX`; past it the handle is invalid and every lookup misses instead of panicking.
fn next<T>(table: &[T]) -> u32 {
    u32::try_from(table.len()).unwrap_or(u32::MAX)
}

impl<'s> Heap<'s> {
    pub fn text<'a>(&'a self, s: Str<'s>) -> &'a str
    where
        's: 'a,
    {
        match s {
            Str::Lit(text) => text,
            Str::Heap(h) => self.strings.get(h as usize).map_or("", |s| s),
        }
    }

    pub fn push_string(&mut self, text: String) -> Str<'s> {
        let h = next(&self.strings);
        self.strings.push(text.into_boxed_str());
        Str::Heap(h)
    }

    pub fn push_array(&mut self, items: Vec<Value<'s>>) -> u32 {
        let h = next(&self.arrays);
        self.arrays.push(items);
        h
    }

    pub fn push_object(&mut self, entries: Vec<(Str<'s>, Value<'s>)>) -> u32 {
        let h = next(&self.objects);
        self.objects.push(entries);
        h
    }

    pub fn push_layer(&mut self, layer: LayerRef) -> u32 {
        let h = next(&self.layers);
        self.layers.push(layer);
        h
    }

    pub fn push_comp(&mut self, comp: Option<Rc<str>>) -> u32 {
        let h = next(&self.comps);
        self.comps.push(comp);
        h
    }

    pub fn push_prop(&mut self, prop: PropRef) -> u32 {
        let h = next(&self.props);
        self.props.push(prop);
        h
    }

    pub fn push_effect(&mut self, effect: EffectObj) -> u32 {
        let h = next(&self.effects);
        self.effects.push(effect);
        h
    }

    pub fn push_closure(&mut self, closure: Closure<'s>) -> u32 {
        let h = next(&self.closures);
        self.closures.push(closure);
        h
    }

    pub fn array(&self, h: u32) -> &[Value<'s>] {
        self.arrays.get(h as usize).map_or(&[], |a| a.as_slice())
    }

    pub fn array_mut(&mut self, h: u32) -> Option<&mut Vec<Value<'s>>> {
        self.arrays.get_mut(h as usize)
    }

    pub fn object(&self, h: u32) -> &[(Str<'s>, Value<'s>)] {
        self.objects.get(h as usize).map_or(&[], |o| o.as_slice())
    }

    pub fn get_key(&self, h: u32, key: &str) -> Option<Value<'s>> {
        self.object(h)
            .iter()
            .find(|(k, _)| self.text(*k) == key)
            .map(|(_, v)| *v)
    }

    /// What finding `key` among object `h`'s entries reads, in operations: one per 16 entries
    /// passed, and one per 16 bytes compared (entries as long as `key` compare byte by byte).
    pub fn key_cost(&self, h: u32, key: &str) -> u64 {
        let entries = self.object(h);
        let compared = entries
            .iter()
            .filter(|(k, _)| self.text(*k).len() == key.len())
            .count()
            .saturating_mul(key.len());
        (entries.len().saturating_add(compared) / 16) as u64
    }

    pub fn set_key(&mut self, h: u32, key: Str<'s>, value: Value<'s>) {
        let name = self.text(key);
        let found = self
            .object(h)
            .iter()
            .position(|(k, _)| self.text(*k) == name);
        if let Some(entries) = self.objects.get_mut(h as usize) {
            match found.and_then(|i| entries.get_mut(i)) {
                Some(entry) => entry.1 = value,
                None => entries.push((key, value)),
            }
        }
    }

    /// A frame for one call, reusing one whose call ended without a closure keeping it.
    pub fn new_frame(&mut self, slots: u32, parent: Option<u32>) -> u32 {
        if let Some(h) = self.free_frames.pop()
            && let Some(frame) = self.frames.get_mut(h as usize)
        {
            frame.slots.clear();
            frame.slots.resize(slots as usize, Value::Undefined);
            frame.parent = parent;
            frame.captured = false;
            return h;
        }
        let h = next(&self.frames);
        self.frames.push(Frame {
            slots: vec![Value::Undefined; slots as usize],
            parent,
            captured: false,
        });
        h
    }

    pub fn release_frame(&mut self, h: u32) {
        if self.frames.get(h as usize).is_some_and(|f| !f.captured) {
            self.free_frames.push(h);
        }
    }
}

/// JavaScript's `Number.prototype.toString()`: the shortest digits that round-trip, in fixed
/// notation for magnitudes in `1e-7..1e21` and exponent notation (`1e+21`, `1.5e-7`) outside.
pub(super) fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x == 0.0 {
        return "0".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let scientific = format!("{:e}", x.abs());
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return format!("{x}");
    };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let Ok(e) = exponent.parse::<i32>() else {
        return format!("{x}");
    };
    let k = digits.len() as i32;
    let n = e + 1;
    let mut out = String::new();
    if x < 0.0 {
        out.push('-');
    }
    let head = |i: i32| digits.get(..i.max(0) as usize).unwrap_or("");
    let tail = |i: i32| digits.get(i.max(0) as usize..).unwrap_or("");
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(head(n));
        out.push('.');
        out.push_str(tail(n));
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(head(1));
        if k > 1 {
            out.push('.');
            out.push_str(tail(1));
        }
        out.push('e');
        out.push(if n >= 1 { '+' } else { '-' });
        out.push_str(&(n - 1).abs().to_string());
    }
    out
}

pub(super) fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JavaScript's string to number conversion (`Number("0x1F")`, `+" 12 "`, `"" * 1`).
pub(super) fn string_to_number(s: &str) -> f64 {
    let t = s.trim_matches(is_js_space);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let radix = match t.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        let body = t.get(2..).unwrap_or("");
        if body.is_empty() {
            return f64::NAN;
        }
        let mut value = 0.0;
        for c in body.chars() {
            match c.to_digit(radix) {
                Some(d) => value = value * f64::from(radix) + f64::from(d),
                None => return f64::NAN,
            }
        }
        return value;
    }
    if decimal_prefix(t) != t.len() {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// The byte length of the longest prefix of `s` that is a decimal literal (sign, digits, point,
/// digits, exponent), 0 when there is none.
fn decimal_prefix(s: &str) -> usize {
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    let digits_from = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let int_end = digits_from(i);
    let mut end = int_end;
    let mut any = int_end > i;
    if b.get(end) == Some(&b'.') {
        let frac_end = digits_from(end + 1);
        if frac_end > end + 1 || any {
            any |= frac_end > end + 1;
            end = frac_end;
        }
    }
    if !any {
        return 0;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let mut j = end + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp_end = digits_from(j);
        if exp_end > j {
            end = exp_end;
        }
    }
    end
}

pub(super) fn parse_float(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_space);
    for (prefix, value) in [
        ("Infinity", f64::INFINITY),
        ("+Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
    ] {
        if t.starts_with(prefix) {
            return value;
        }
    }
    let end = decimal_prefix(t);
    if end == 0 {
        return f64::NAN;
    }
    t.get(..end)
        .and_then(|p| p.parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}

pub(super) fn parse_int(s: &str, radix: Option<f64>) -> f64 {
    let mut t = s.trim_start_matches(is_js_space);
    let mut sign = 1.0;
    if let Some(rest) = t.strip_prefix('-') {
        sign = -1.0;
        t = rest;
    } else if let Some(rest) = t.strip_prefix('+') {
        t = rest;
    }
    let mut radix = radix.map_or(0, to_int32);
    let mut strip_hex = true;
    if radix != 0 {
        if !(2..=36).contains(&radix) {
            return f64::NAN;
        }
        strip_hex = radix == 16;
    } else {
        radix = 10;
    }
    if strip_hex && let Some(rest) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        t = rest;
        radix = 16;
    }
    let radix = radix as u32;
    let mut value = 0.0;
    let mut any = false;
    for c in t.chars() {
        let Some(d) = c.to_digit(radix) else { break };
        value = value * f64::from(radix) + f64::from(d);
        any = true;
    }
    if any { sign * value } else { f64::NAN }
}

/// JavaScript's ToInt32.
pub(super) fn to_int32(x: f64) -> i32 {
    to_uint32(x) as i32
}

/// JavaScript's ToUint32.
pub(super) fn to_uint32(x: f64) -> u32 {
    if !x.is_finite() {
        return 0;
    }
    let m = x.trunc().rem_euclid(4_294_967_296.0);
    m as u32
}

/// The length of `s` in UTF-16 units, as JavaScript's `length`.
pub(super) fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        s.len()
    } else {
        s.encode_utf16().count()
    }
}

/// `s` as UTF-16 units, the representation JavaScript's string indices count in.
pub(super) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(super) fn from_units(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Compares two strings by UTF-16 units, JavaScript's order for `<` and `sort`.
pub(super) fn compare_strings(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.cmp(b)
    } else {
        a.encode_utf16().cmp(b.encode_utf16())
    }
}

/// JavaScript's `**` (`Math.pow`): IEEE `pow` except that a NaN exponent, and `±1` to an
/// infinite power, give NaN.
pub(super) fn js_pow(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() || (base.abs() == 1.0 && exponent.is_infinite()) {
        f64::NAN
    } else {
        base.powf(exponent)
    }
}
