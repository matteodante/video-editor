//! After Effects compatible expressions on property values.
//!
//! An expression is compiled once ([`Program::compile`]) and evaluated per frame
//! ([`Program::evaluate`]) against a [`Host`] that reads the project. Evaluation is deterministic:
//! an operation budget charged through the host bounds it (never wall clock), `random`, `noise`
//! and `wiggle` are pure functions of the layer, the property, the seed and the time, and there is
//! no `Date`. The language is the JavaScript subset expressions use in practice (variables,
//! functions, conditionals, loops, arrays, objects, strings) with After Effects vector math
//! (`[1, 2] + [3, 4]` adds per component).
//!
//! Values cross the host boundary in the engine's native units ([`PropertyValue`]) and are seen by
//! the expression in After Effects units: a position (and `x`, `y`) counts from the composition's
//! top-left corner instead of its centre, and opacity runs 0..100 instead of 0..1.

use std::fmt;
use std::rc::Rc;

use editor_types::property::{PropertyId, PropertyValue};

mod ae;
mod ast;
mod builtins;
mod eval;
pub mod legacy;
mod lexer;
mod noise;
mod parser;
mod references;
mod resolve;
#[cfg(test)]
mod tests;
mod units;
mod value;

/// The longest source accepted, in UTF-16 code units.
pub const MAX_SOURCE_UNITS: usize = 65_536;

/// Operations one top-level evaluation may spend, nested references included. The host charges
/// them ([`Host::charge`]) so a chain of expressions shares one budget.
pub const MAX_OPERATIONS: u64 = 1_000_000;

pub(crate) use eval::{BUDGET_MESSAGE, STACK_MESSAGE};

/// A compile or run error with its place in the source: 1-based `line` and `column`, and the
/// UTF-16 range `start..end` (what a text field's selection uses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub line: u32,
    pub column: u32,
    pub start: u32,
    pub end: u32,
}

impl Diagnostic {
    /// An error that belongs to no particular place (the whole source).
    pub fn whole(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: 1,
            column: 1,
            start: 0,
            end: 0,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

/// What a program can read beyond its own layer, known from the source alone. `items` lists the
/// layers named by string literals, with the composition they were looked up in (`None` for
/// `thisComp.layer("title")` and `prop("title", "x")`, `Some("c")` for `comp("c").layer("x")`).
/// `dynamic` is set when a lookup takes a computed argument or an index, or follows a value
/// (`parent`, a Layer Control), so the program may read any layer of any composition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct References {
    pub items: Vec<(Option<String>, String)>,
    pub dynamic: bool,
}

/// A compiled expression.
#[derive(Debug)]
pub struct Program {
    source: String,
    script: ast::Script,
    references: References,
}

impl Program {
    pub fn compile(source: &str) -> Result<Program, Diagnostic> {
        let (script, references) = parser::parse(source)?;
        Ok(Program {
            source: source.to_owned(),
            script,
            references,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn references(&self) -> &References {
        &self.references
    }

    /// Runs the program for one property at one frame and returns the result in native units,
    /// converted to the property's kind. Errors carry the place that failed.
    pub fn evaluate(
        &self,
        host: &mut dyn Host,
        input: &Input<'_>,
    ) -> Result<PropertyValue, Diagnostic> {
        eval::run(&self.script, host, input)
    }
}

/// A layer as an expression sees it: an item of a composition's timeline. `comp: None` is the
/// timeline being evaluated.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LayerRef {
    pub comp: Option<Rc<str>>,
    pub item: Rc<str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CompInfo {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub fps: f64,
    pub duration_frames: f64,
    pub num_layers: usize,
}

/// Frames count on the layer's composition timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerInfo {
    pub name: String,
    pub index: usize,
    pub in_frame: f64,
    pub out_frame: f64,
    pub start_frame: f64,
    pub width: f64,
    pub height: f64,
    pub parent: Option<Rc<str>>,
}

/// An effect or Expression Control as `effect(...)` finds it, with its parameters in order
/// (`effect("Accent")("Color")`, `effect("Accent")(1)`).
#[derive(Clone, Debug, PartialEq)]
pub struct EffectInfo {
    pub name: String,
    pub params: Vec<(String, PropertyId)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup<'a> {
    Name(&'a str),
    /// 1-based, as in After Effects.
    Index(usize),
}

/// A keyframe on a composition timeline frame, value in native units.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub frame: f64,
    pub value: PropertyValue,
}

/// What an expression reads from the project. Frames count on the composition timeline of the
/// layer asked about; values are native.
pub trait Host {
    /// Spends `operations` from the shared budget; `false` once it is exhausted.
    fn charge(&mut self, operations: u64) -> bool;
    /// The composition `comp` (the one being evaluated when `None`).
    fn comp(&mut self, comp: Option<&str>) -> Option<CompInfo>;
    /// The item id `layer(...)` names in `comp`.
    fn layer_id(&mut self, comp: Option<&str>, key: Lookup<'_>) -> Option<Rc<str>>;
    fn layer(&mut self, layer: &LayerRef) -> Option<LayerInfo>;
    /// The value at `frame`, after links and expressions, or before expressions when
    /// `pre_expression` (a property reading itself always reads that way).
    fn value(
        &mut self,
        layer: &LayerRef,
        property: &PropertyId,
        frame: f64,
        pre_expression: bool,
    ) -> Result<PropertyValue, String>;
    fn keys(&mut self, layer: &LayerRef, property: &PropertyId) -> Vec<Key>;
    fn effect(&mut self, layer: &LayerRef, key: Lookup<'_>) -> Option<EffectInfo>;
    /// `[left, top, width, height]` in layer space (origin at the layer box's top-left corner).
    fn source_rect(
        &mut self,
        layer: &LayerRef,
        frame: f64,
        include_extents: bool,
    ) -> Option<[f64; 4]>;
    /// The affine `[a, b, c, d, e, f]` that maps layer space to composition space (origin at the
    /// top-left corner): `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
    fn layer_to_comp(&mut self, layer: &LayerRef, frame: f64) -> Option<[f64; 6]>;
    /// The property a registry key names (`"fontSize"`, `"control:slider:amount"`).
    fn property_id(&mut self, key: &str) -> Option<PropertyId>;
    /// The stable registry key of a property; seeds `random`, `noise` and `wiggle`.
    fn property_key(&mut self, property: &PropertyId) -> String;
    /// How deep in native recursion this evaluation starts. Expressions that read each other run
    /// nested on one stack, so the evaluator's recursion cap bounds the whole chain: an expression
    /// another one reads starts where its reader was ([`Host::reading_at`]). 0 at the top.
    fn native_depth(&mut self) -> u32 {
        0
    }
    /// Before a host read, which may run other expressions: the evaluator's native depth now.
    fn reading_at(&mut self, _native_depth: u32) {}
    /// After a read that may have run other expressions: whether one of them hit the recursion
    /// cap. The reader shares that stack, so it is out of stack too.
    fn out_of_stack(&mut self) -> bool {
        false
    }
    /// After a read that may have run other expressions or walked deep chains: whether the
    /// shared operation budget ran out.
    fn out_of_budget(&mut self) -> bool {
        false
    }
}

/// The property being evaluated: its layer (in the composition being evaluated), the frame and
/// the value before the expression, native.
#[derive(Clone, Debug)]
pub struct Input<'a> {
    pub layer: Rc<str>,
    pub property: &'a PropertyId,
    pub frame: f64,
    pub value: &'a PropertyValue,
}

/// JavaScript `Math.max` (`NaN` wins, `+0` beats `-0`).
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

/// JavaScript `Math.hypot(x, y)` with Kahan summation matching V8.
pub(crate) fn js_hypot(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let values = [x.abs(), y.abs()];
    let max = values[0].max(values[1]);
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut compensation) = (0.0f64, 0.0f64);
    for v in values {
        let n = v / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}
