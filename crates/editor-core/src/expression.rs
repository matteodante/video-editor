//! 0.1.11's property expressions (`studio/src/features/keyframes/utils/property-expression.ts`): a small language of
//! numbers and two-component vectors, `+ - * /`, parentheses, `[x, y]`, the names `value`, `preValue`, `frame` and
//! `time`, the functions `abs`, `sin`, `cos`, `min`, `max`, `clamp`, `lerp` and `prop("item", "property")`, read by a
//! recursive descent that evaluates as it parses, in 0.1.11's order (a `prop` reference is resolved where it is read,
//! before whatever error follows it). Any error, a non-finite result included, gives back the value before the
//! expression and its message.
//!
//! The source is read as JavaScript reads it, in UTF-16 units: its length limit, the positions in the messages, the
//! whitespace (`\s`) and a character outside the language all count units.

/// A property's value: a number or a vector (`ExpressionValue`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Scalar(f64),
    Vector([f64; 2]),
}

impl Value {
    pub fn is_vector(self) -> bool {
        matches!(self, Value::Vector(_))
    }
}

/// The properties an expression may read with `prop` and a link or an expression may drive
/// (`isDirectLinkableProperty`): the transform's scalars, a shape's, and the three vectors.
pub const DIRECT_LINKABLE: [&str; 19] = [
    "x",
    "y",
    "width",
    "height",
    "anchorX",
    "anchorY",
    "rotation",
    "opacity",
    "cornerRadius",
    "trimPathStart",
    "trimPathEnd",
    "trimPathOffset",
    "taperStartWidth",
    "taperEndWidth",
    "taperStartLength",
    "taperEndLength",
    "position",
    "scale",
    "anchor",
];

/// The vector properties (`isVectorAnimatableProperty`).
pub fn is_vector_property(name: &str) -> bool {
    matches!(name, "position" | "scale" | "anchor")
}

/// `isExpressionValueCompatible`: a vector for a vector property, a number for any other.
pub fn compatible(property: &str, value: Value) -> bool {
    is_vector_property(property) == value.is_vector()
}

/// What an expression reads besides its source (`PropertyExpressionContext`): the value before it, the composition's
/// frame and frame rate, and another layer's property (`None` when it cannot be read).
pub struct Context<'a> {
    pub pre_value: Value,
    pub global_frame: f64,
    pub fps: f64,
    pub resolve: &'a mut dyn FnMut(&str, &str) -> Option<Value>,
}

const MAX_SOURCE_LENGTH: usize = 2048;
const MAX_TOKENS: usize = 512;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Number,
    Identifier,
    Str,
    Punctuation,
    Eof,
}

struct Token {
    kind: Kind,
    /// the token's text (a string's without its quotes and escapes), as UTF-16 units
    text: Vec<u16>,
    position: usize,
}

impl Token {
    fn is(&self, punctuation: char) -> bool {
        self.text.len() == 1 && self.text[0] == punctuation as u16
    }
}

/// JavaScript's `\s` on one UTF-16 unit.
fn is_space(u: u16) -> bool {
    matches!(
        u,
        0x09..=0x0D
            | 0x20
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

fn is_number_unit(u: u16) -> bool {
    u == b'.' as u16 || (b'0' as u16..=b'9' as u16).contains(&u)
}

fn is_identifier_start(u: u16) -> bool {
    u == b'_' as u16
        || (b'A' as u16..=b'Z' as u16).contains(&u)
        || (b'a' as u16..=b'z' as u16).contains(&u)
}

fn is_identifier_unit(u: u16) -> bool {
    is_identifier_start(u) || (b'0' as u16..=b'9' as u16).contains(&u)
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// A unit as JavaScript would put it in a message; a lone surrogate (half of a character outside the language) as
/// `\u` and its hexadecimal code, as the fixture writes it.
fn unit_text(u: u16) -> String {
    if (0xD800..=0xDFFF).contains(&u) {
        format!("\\u{u:x}")
    } else {
        text(&[u])
    }
}

fn tokenize(source: &[u16]) -> Result<Vec<Token>, String> {
    if source.len() > MAX_SOURCE_LENGTH {
        return Err("Expression is too long".into());
    }
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < source.len() {
        let u = source[i];
        if is_space(u) {
            i += 1;
            continue;
        }
        let start = i;
        if is_number_unit(u) {
            let mut dots = 0;
            while i < source.len() && is_number_unit(source[i]) {
                if source[i] == b'.' as u16 {
                    dots += 1;
                }
                i += 1;
            }
            let value = text(&source[start..i]);
            let finite = value.parse::<f64>().is_ok_and(f64::is_finite);
            if dots > 1 || value == "." || !finite {
                return Err(format!("Invalid number at {}", start + 1));
            }
            tokens.push(Token {
                kind: Kind::Number,
                text: source[start..i].to_vec(),
                position: start,
            });
        } else if is_identifier_start(u) {
            i += 1;
            while i < source.len() && is_identifier_unit(source[i]) {
                i += 1;
            }
            tokens.push(Token {
                kind: Kind::Identifier,
                text: source[start..i].to_vec(),
                position: start,
            });
        } else if u == b'"' as u16 || u == b'\'' as u16 {
            let quote = u;
            i += 1;
            let mut value = Vec::new();
            while i < source.len() && source[i] != quote {
                if source[i] == b'\\' as u16 {
                    i += 1;
                }
                if i >= source.len() {
                    return Err(format!("Unterminated string at {}", start + 1));
                }
                value.push(source[i]);
                i += 1;
            }
            if source.get(i) != Some(&quote) {
                return Err(format!("Unterminated string at {}", start + 1));
            }
            i += 1;
            tokens.push(Token {
                kind: Kind::Str,
                text: value,
                position: start,
            });
        } else if "+-*/(),[]".encode_utf16().any(|p| p == u) {
            i += 1;
            tokens.push(Token {
                kind: Kind::Punctuation,
                text: vec![u],
                position: start,
            });
        } else {
            return Err(format!(
                "Unexpected character \"{}\" at {}",
                unit_text(u),
                start + 1
            ));
        }
        if tokens.len() > MAX_TOKENS {
            return Err("Expression has too many tokens".into());
        }
    }
    tokens.push(Token {
        kind: Kind::Eof,
        text: Vec::new(),
        position: source.len(),
    });
    Ok(tokens)
}

/// `Math.min` and `Math.max`: NaN wins, and of two zeros the negative is the smaller.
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

pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0.0 && b == 0.0 {
        if a.is_sign_negative() { b } else { a }
    } else if a > b {
        a
    } else {
        b
    }
}

fn map_unary(v: Value, f: impl Fn(f64) -> f64) -> Value {
    match v {
        Value::Scalar(s) => Value::Scalar(f(s)),
        Value::Vector([x, y]) => Value::Vector([f(x), f(y)]),
    }
}

fn map_binary(a: Value, b: Value, f: impl Fn(f64, f64) -> f64) -> Value {
    match (a, b) {
        (Value::Vector([ax, ay]), Value::Vector([bx, by])) => Value::Vector([f(ax, bx), f(ay, by)]),
        (Value::Vector([ax, ay]), Value::Scalar(s)) => Value::Vector([f(ax, s), f(ay, s)]),
        (Value::Scalar(s), Value::Vector([bx, by])) => Value::Vector([f(s, bx), f(s, by)]),
        (Value::Scalar(x), Value::Scalar(y)) => Value::Scalar(f(x, y)),
    }
}

struct Parser<'t, 'c, 'r> {
    tokens: &'t [Token],
    index: usize,
    depth: usize,
    context: &'c mut Context<'r>,
}

impl Parser<'_, '_, '_> {
    fn current(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn consume(&mut self, expected: Option<char>) -> Result<usize, String> {
        let token = self.current();
        if let Some(p) = expected
            && !(token.kind != Kind::Eof && token.is(p))
        {
            return Err(format!("Expected \"{p}\" at {}", token.position + 1));
        }
        self.index += 1;
        Ok(self.index - 1)
    }

    fn parse(&mut self) -> Result<Value, String> {
        let value = self.additive()?;
        if self.current().kind != Kind::Eof {
            return Err(format!(
                "Unexpected token at {}",
                self.current().position + 1
            ));
        }
        let finite = match value {
            Value::Scalar(s) => s.is_finite(),
            Value::Vector([x, y]) => x.is_finite() && y.is_finite(),
        };
        if !finite {
            return Err("Expression produced a non-finite value".into());
        }
        Ok(value)
    }

    /// whether the current token is the punctuation `p` (an operator is matched on the token's text, as 0.1.11 does)
    fn at(&self, p: char) -> bool {
        self.current().is(p)
    }

    fn additive(&mut self) -> Result<Value, String> {
        let mut value = self.multiplicative()?;
        while self.at('+') || self.at('-') {
            let plus = self.at('+');
            self.consume(None)?;
            let right = self.multiplicative()?;
            value = if plus {
                map_binary(value, right, |a, b| a + b)
            } else {
                map_binary(value, right, |a, b| a - b)
            };
        }
        Ok(value)
    }

    fn multiplicative(&mut self) -> Result<Value, String> {
        let mut value = self.unary()?;
        while self.at('*') || self.at('/') {
            let times = self.at('*');
            self.consume(None)?;
            let right = self.unary()?;
            if !times {
                let zero = match right {
                    Value::Vector([x, y]) => x == 0.0 || y == 0.0,
                    Value::Scalar(s) => s == 0.0,
                };
                if zero {
                    return Err("Division by zero".into());
                }
            }
            value = if times {
                map_binary(value, right, |a, b| a * b)
            } else {
                map_binary(value, right, |a, b| a / b)
            };
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<Value, String> {
        if self.at('+') {
            self.consume(Some('+'))?;
            return self.unary();
        }
        if self.at('-') {
            self.consume(Some('-'))?;
            return Ok(map_unary(self.unary()?, |v| -v));
        }
        self.depth += 1;
        let value = if self.depth > MAX_DEPTH {
            Err("Expression is too deeply nested".into())
        } else {
            self.primary()
        };
        self.depth -= 1;
        value
    }

    fn primary(&mut self) -> Result<Value, String> {
        let token = self.current();
        match token.kind {
            Kind::Number => {
                let v = text(&token.text)
                    .parse::<f64>()
                    .expect("a number token reads");
                self.index += 1;
                Ok(Value::Scalar(v))
            }
            _ if token.is('(') => {
                self.consume(Some('('))?;
                let value = self.additive()?;
                self.consume(Some(')'))?;
                Ok(value)
            }
            _ if token.is('[') => {
                self.consume(Some('['))?;
                let x = scalar(self.additive()?, "Vector X")?;
                self.consume(Some(','))?;
                let y = scalar(self.additive()?, "Vector Y")?;
                self.consume(Some(']'))?;
                Ok(Value::Vector([x, y]))
            }
            Kind::Identifier => self.identifier(),
            _ => Err(format!("Expected a value at {}", token.position + 1)),
        }
    }

    fn identifier(&mut self) -> Result<Value, String> {
        let at = self.consume(None)?;
        let name = text(&self.tokens[at].text);
        match name.as_str() {
            "value" | "preValue" => return Ok(self.context.pre_value),
            "frame" => return Ok(Value::Scalar(self.context.global_frame)),
            "time" => {
                return Ok(Value::Scalar(
                    self.context.global_frame / self.context.fps.max(1.0),
                ));
            }
            _ => {}
        }
        if !self.at('(') {
            return Err(format!("Unknown identifier \"{name}\""));
        }
        self.consume(Some('('))?;
        if name == "prop" {
            return self.property_reference();
        }
        let mut args = Vec::new();
        if !self.at(')') {
            loop {
                args.push(self.additive()?);
                if !self.at(',') {
                    break;
                }
                self.consume(Some(','))?;
            }
        }
        self.consume(Some(')'))?;
        builtin(&name, &args)
    }

    fn property_reference(&mut self) -> Result<Value, String> {
        let item = self.string("Layer ID")?;
        self.consume(Some(','))?;
        let property = self.string("Property")?;
        self.consume(Some(')'))?;
        if !DIRECT_LINKABLE.contains(&property.as_str()) {
            return Err(format!("Unknown property \"{property}\""));
        }
        (self.context.resolve)(&item, &property)
            .ok_or_else(|| "Property reference is unavailable".into())
    }

    fn string(&mut self, label: &str) -> Result<String, String> {
        let token = self.current();
        if token.kind != Kind::Str {
            return Err(format!("{label} must be a quoted string"));
        }
        let value = text(&token.text);
        self.index += 1;
        Ok(value)
    }
}

fn scalar(v: Value, label: &str) -> Result<f64, String> {
    match v {
        Value::Scalar(s) => Ok(s),
        Value::Vector(_) => Err(format!("{label} must be a scalar")),
    }
}

fn builtin(name: &str, args: &[Value]) -> Result<Value, String> {
    match name {
        "abs" | "sin" | "cos" => {
            if args.len() != 1 {
                return Err(format!("{name} expects 1 argument"));
            }
            Ok(match name {
                "abs" => map_unary(args[0], f64::abs),
                "sin" => map_unary(args[0], f64::sin),
                _ => map_unary(args[0], f64::cos),
            })
        }
        "min" | "max" => {
            if args.len() < 2 {
                return Err(format!("{name} expects at least 2 arguments"));
            }
            let f = if name == "min" { js_min } else { js_max };
            Ok(args[1..].iter().fold(args[0], |r, &v| map_binary(r, v, f)))
        }
        "clamp" => {
            if args.len() != 3 {
                return Err("clamp expects 3 arguments".into());
            }
            Ok(map_binary(
                map_binary(args[0], args[1], js_max),
                args[2],
                js_min,
            ))
        }
        "lerp" => {
            if args.len() != 3 {
                return Err("lerp expects 3 arguments".into());
            }
            let amount = scalar(args[2], "lerp amount")?;
            Ok(map_binary(args[0], args[1], |from, to| {
                from + (to - from) * amount
            }))
        }
        _ => Err(format!("Unknown function \"{name}\"")),
    }
}

/// `evaluatePropertyExpression`: the expression's value, or the value before it and the error's message.
pub fn evaluate(source: &str, context: &mut Context<'_>) -> (Value, Option<String>) {
    let units: Vec<u16> = source.encode_utf16().collect();
    let pre = context.pre_value;
    let result = tokenize(&units).and_then(|tokens| {
        Parser {
            tokens: &tokens,
            index: 0,
            depth: 0,
            context,
        }
        .parse()
    });
    match result {
        Ok(v) => (v, None),
        Err(e) => (pre, Some(e)),
    }
}

/// The names of the items a source's `prop` references read, as the tokenizer sees them: every string token that
/// follows `prop (`; a source the tokenizer refuses reads none.
pub fn referenced_properties(source: &str) -> Vec<(String, String)> {
    let units: Vec<u16> = source.encode_utf16().collect();
    let Ok(tokens) = tokenize(&units) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for w in tokens.windows(6) {
        if w[0].kind == Kind::Identifier
            && text(&w[0].text) == "prop"
            && w[1].is('(')
            && w[2].kind == Kind::Str
            && w[3].is(',')
            && w[4].kind == Kind::Str
            && w[5].is(')')
        {
            out.push((text(&w[2].text), text(&w[4].text)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(source: &str, pre: Value) -> (Value, Option<String>) {
        let mut resolve = |item: &str, property: &str| match (item, property) {
            ("a", "x") => Some(Value::Scalar(2.0)),
            ("a", "position") => Some(Value::Vector([1.0, -1.0])),
            _ => None,
        };
        evaluate(
            source,
            &mut Context {
                pre_value: pre,
                global_frame: 30.0,
                fps: 30.0,
                resolve: &mut resolve,
            },
        )
    }

    #[test]
    fn evaluates_in_order_and_falls_back() {
        assert_eq!(
            eval("value * 2 + frame", Value::Scalar(1.5)).0,
            Value::Scalar(33.0)
        );
        assert_eq!(eval("time", Value::Scalar(0.0)).0, Value::Scalar(1.0));
        assert_eq!(
            eval(
                "prop('a', 'position') * prop(\"a\", \"x\")",
                Value::Scalar(0.0)
            )
            .0,
            Value::Vector([2.0, -2.0])
        );
        let (v, e) = eval("value / 0", Value::Scalar(7.0));
        assert_eq!(
            (v, e.as_deref()),
            (Value::Scalar(7.0), Some("Division by zero"))
        );
        assert_eq!(
            eval("1e5", Value::Scalar(4.0)).1.as_deref(),
            Some("Unexpected token at 2")
        );
        assert!(eval("max(-0, 0)", Value::Scalar(0.0)).0 == Value::Scalar(0.0));
        let Value::Scalar(z) = eval("min(0, -0)", Value::Scalar(1.0)).0 else {
            panic!("a number")
        };
        assert!(z == 0.0 && z.is_sign_negative());
    }

    #[test]
    fn finds_the_properties_a_source_reads() {
        assert_eq!(
            referenced_properties("prop('a', 'trimPathEnd') + prop(\"b\",\"x\")"),
            vec![
                ("a".to_string(), "trimPathEnd".to_string()),
                ("b".to_string(), "x".to_string())
            ]
        );
    }
}
