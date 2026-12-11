//! The tree-walking evaluator: statements, expressions, variables, functions and the
//! JavaScript conversions. Builtins live in `builtins.rs`, After Effects objects in `ae.rs`.
//!
//! Bounds: every node and loop iteration spends one operation (charged to the host in batches of
//! [`BATCH`]), allocations spend one per element, and running out is an uncatchable RangeError
//! at the node that ran out. Work that grows with a value spends with it too, so the budget bounds
//! time and not only steps: reading a string operand (comparing it, converting it to a number,
//! taking its `length`) spends one operation per 16 bytes ([`Eval::read_str`]), and looking a key
//! up in an object one per 16 entries and bytes compared ([`Heap::key_cost`]). Native recursion is
//! capped by [`MAX_NATIVE_DEPTH`] and user calls by [`MAX_CALL_DEPTH`]; both give an uncatchable
//! RangeError. The native depth carries across expressions that read each other, as the budget
//! does: one the reader's host read runs starts as deep as the reader was ([`Host::native_depth`]).

use std::rc::Rc;

use editor_types::property::{PropertyId, PropertyKind, PropertyValue};

use super::ast::*;
use super::resolve::line_column;
use super::units;
use super::value::*;
use super::{CompInfo, Diagnostic, Host, Input};

/// Operations spent locally before they are charged to the host.
pub(super) const BATCH: u64 = 32;
pub(super) const MAX_CALL_DEPTH: u32 = 64;
/// Nested evaluation steps (expressions and statements, across calls and across the expressions
/// a chain reads through). Sized so the deepest chain fits in about 1.2 MB of stack in an
/// unoptimised build (a fifth of that optimised).
const MAX_NATIVE_DEPTH: u32 = 512;

pub(crate) const BUDGET_MESSAGE: &str = "RangeError: the expression ran past its operation budget";
pub(crate) const STACK_MESSAGE: &str = "RangeError: Maximum call stack size exceeded";

/// An abrupt completion. `Error` and `Value` are what `try`/`catch` sees; `Fatal` (budget,
/// recursion) unwinds the whole evaluation and skips `finally`.
#[derive(Debug)]
pub(super) enum Throw<'s> {
    Error {
        name: &'static str,
        message: String,
        span: Span,
    },
    Value {
        value: Value<'s>,
        span: Span,
    },
    Fatal {
        message: String,
        span: Span,
    },
}

pub(super) type R<'s, T> = Result<T, Box<Throw<'s>>>;

pub(super) fn error<'s>(
    name: &'static str,
    message: impl Into<String>,
    span: Span,
) -> Box<Throw<'s>> {
    Box::new(Throw::Error {
        name,
        message: message.into(),
        span,
    })
}

pub(super) fn type_error<'s>(message: impl Into<String>, span: Span) -> Box<Throw<'s>> {
    error("TypeError", message, span)
}

pub(super) fn range_error<'s>(message: impl Into<String>, span: Span) -> Box<Throw<'s>> {
    error("RangeError", message, span)
}

pub(super) fn reference_error<'s>(message: impl Into<String>, span: Span) -> Box<Throw<'s>> {
    error("ReferenceError", message, span)
}

pub(super) fn fatal<'s>(message: &str, span: Span) -> Box<Throw<'s>> {
    Box::new(Throw::Fatal {
        message: message.to_owned(),
        span,
    })
}

pub(super) enum Flow<'s> {
    Normal,
    Break,
    Continue,
    Return(Value<'s>, Span),
}

/// What a call expression calls.
enum Target<'s> {
    Method {
        recv: Value<'s>,
        atom: Option<Atom>,
        name: Str<'s>,
    },
    Builtin(Builtin),
    Value(Value<'s>),
}

const ARGS_INLINE: usize = 6;

/// Call arguments, inline up to [`ARGS_INLINE`] so a builtin call does not allocate.
pub(super) struct Args<'s> {
    len: usize,
    inline: [Value<'s>; ARGS_INLINE],
    spill: Vec<Value<'s>>,
}

impl<'s> Args<'s> {
    pub fn new() -> Self {
        Args {
            len: 0,
            inline: [Value::Undefined; ARGS_INLINE],
            spill: Vec::new(),
        }
    }

    pub fn push(&mut self, v: Value<'s>) {
        if self.spill.is_empty() {
            if let Some(slot) = self.inline.get_mut(self.len) {
                *slot = v;
                self.len += 1;
                return;
            }
            self.spill.extend_from_slice(&self.inline);
        }
        self.spill.push(v);
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[Value<'s>] {
        if self.spill.is_empty() {
            self.inline.get(..self.len).unwrap_or(&[])
        } else {
            &self.spill
        }
    }

    fn as_mut_slice(&mut self) -> &mut [Value<'s>] {
        if self.spill.is_empty() {
            self.inline.get_mut(..self.len).unwrap_or(&mut [])
        } else {
            &mut self.spill
        }
    }

    /// Argument `i`, `undefined` when missing.
    pub fn get(&self, i: usize) -> Value<'s> {
        self.as_slice().get(i).copied().unwrap_or(Value::Undefined)
    }

    /// Argument `i` when given and not `undefined`.
    pub fn opt(&self, i: usize) -> Option<Value<'s>> {
        match self.as_slice().get(i) {
            None | Some(Value::Undefined) => None,
            Some(v) => Some(*v),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
}

/// The seeded random stream (`seedRandom`, `random`, `gaussRandom`).
pub(super) struct Rand {
    pub seed: f64,
    pub timeless: bool,
    pub counter: u64,
}

/// Values made at most once per evaluation.
#[derive(Default)]
pub(super) struct Cache {
    pub this_layer: Option<u32>,
    pub this_prop: Option<u32>,
    pub this_comp: Option<u32>,
    /// `value` in After Effects units (re-read after `posterizeTime`).
    pub value: Option<PropertyValue>,
    /// The seed of this layer and property for `random` and `wiggle`.
    pub key_hash: Option<u64>,
}

pub(super) struct Eval<'s, 'h> {
    pub script: &'s Script,
    pub host: &'h mut dyn Host,
    pub input: &'h Input<'h>,
    pub heap: Heap<'s>,
    pending: u64,
    native_depth: u32,
    call_depth: u32,
    frame: u32,
    completion: Option<(Value<'s>, Span)>,
    /// Compositions read so far (`None` is the one being evaluated).
    pub comps: Vec<(Option<Rc<str>>, CompInfo)>,
    /// `posterizeTime(fps)` in effect.
    pub posterize: Option<f64>,
    pub rand: Rand,
    pub cache: Cache,
}

pub(super) fn run(
    script: &Script,
    host: &mut dyn Host,
    input: &Input<'_>,
) -> Result<PropertyValue, Diagnostic> {
    let native_depth = host.native_depth();
    let mut ev = Eval {
        script,
        host,
        input,
        heap: Heap::default(),
        pending: 0,
        native_depth,
        call_depth: 0,
        frame: 0,
        completion: None,
        comps: Vec::new(),
        posterize: None,
        rand: Rand {
            seed: 0.0,
            timeless: false,
            counter: 0,
        },
        cache: Cache::default(),
    };
    let outcome = ev.program();
    let pending = std::mem::take(&mut ev.pending);
    if pending > 0 {
        ev.host.charge(pending);
    }
    outcome.map_err(|t| ev.diagnostic(&t))
}

impl<'s, 'h> Eval<'s, 'h> {
    // ---- budget ----

    pub fn spend(&mut self, ops: u64, span: Span) -> R<'s, ()> {
        self.pending = self.pending.saturating_add(ops);
        if self.pending >= BATCH {
            self.charge_pending(span)
        } else {
            Ok(())
        }
    }

    /// Spends for reading all of `v` when it is a string: one operation per 16 bytes, as building
    /// it cost, so an operation repeated on one long string stays within the budget.
    pub fn read_str(&mut self, v: Value<'s>, span: Span) -> R<'s, ()> {
        match v {
            Value::Str(s) => {
                let bytes = self.heap.text(s).len() as u64;
                self.spend(bytes / 16, span)
            }
            _ => Ok(()),
        }
    }

    /// Before a host read, which may run other expressions on the same budget and stack: charges
    /// the pending operations and tells the host how deep this evaluation is.
    pub fn flush(&mut self, span: Span) -> R<'s, ()> {
        self.charge_pending(span)?;
        self.host.reading_at(self.native_depth);
        Ok(())
    }

    /// After a host read that may have run other expressions: one that hit the recursion cap or
    /// exhausted the shared budget leaves this evaluation stopped too, as uncatchable as running
    /// out directly.
    pub fn after_read(&mut self, span: Span) -> R<'s, ()> {
        if self.host.out_of_stack() {
            Err(fatal(STACK_MESSAGE, span))
        } else if self.host.out_of_budget() {
            Err(fatal(BUDGET_MESSAGE, span))
        } else {
            Ok(())
        }
    }

    /// Charges the pending operations now.
    ///
    /// A large charge (a big allocation) goes to the host in pieces of at most [`BATCH`], so the
    /// host is never charged more than one piece past its budget.
    fn charge_pending(&mut self, span: Span) -> R<'s, ()> {
        while self.pending > 0 {
            let n = self.pending.min(BATCH);
            self.pending -= n;
            if !self.host.charge(n) {
                self.pending = 0;
                return Err(fatal(BUDGET_MESSAGE, span));
            }
        }
        Ok(())
    }

    // ---- program and statements ----

    fn program(&mut self) -> R<'s, PropertyValue> {
        let script = self.script;
        self.frame = self.heap.new_frame(script.num_slots, None);
        self.enter_scope(&script.scope)?;
        let mut result = None;
        for stmt in &script.body {
            if let Flow::Return(v, span) = self.stmt(stmt)? {
                result = Some((v, span));
                break;
            }
        }
        let Some((v, span)) = result.or_else(|| self.completion.take()) else {
            return Ok(self.input.value.clone());
        };
        self.result(v, span)
    }

    fn diagnostic(&mut self, t: &Throw<'s>) -> Diagnostic {
        let (message, span) = match t {
            Throw::Error {
                name,
                message,
                span,
            } => (format!("{name}: {message}"), *span),
            Throw::Fatal { message, span } => (message.clone(), *span),
            Throw::Value { value, span } => (self.uncaught(*value), *span),
        };
        let (line, column) = line_column(&self.script.line_starts, span.start);
        Diagnostic {
            message,
            line,
            column,
            start: span.start,
            end: span.end,
        }
    }

    /// The message of an uncaught `throw`: `Name: message` for an error object, else `Error:`
    /// and the value as a string.
    fn uncaught(&mut self, value: Value<'s>) -> String {
        if let Value::Object(h) = value
            && let (Some(Value::Str(name)), Some(Value::Str(message))) = (
                self.heap.get_key(h, "name"),
                self.heap.get_key(h, "message"),
            )
        {
            return format!("{}: {}", self.heap.text(name), self.heap.text(message));
        }
        let text = self
            .stringify(value, Span::default())
            .unwrap_or_else(|_| "[object]".to_owned());
        format!("Error: {text}")
    }

    fn enter_scope(&mut self, scope: &'s Scope) -> R<'s, ()> {
        for &slot in &scope.lexical {
            self.set_slot(0, slot, Value::Uninit);
        }
        for f in &scope.functions {
            let v = self.closure(&f.def, f.span)?;
            self.set_slot(0, f.slot, v);
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &'s Stmt) -> R<'s, Flow<'s>> {
        self.native_depth += 1;
        let r = if self.native_depth > MAX_NATIVE_DEPTH {
            Err(fatal(STACK_MESSAGE, Span::default()))
        } else {
            self.stmt_inner(stmt)
        };
        self.native_depth -= 1;
        r
    }

    fn block(&mut self, block: &'s Block) -> R<'s, Flow<'s>> {
        self.enter_scope(&block.scope)?;
        self.stmts(&block.body)
    }

    fn stmts(&mut self, stmts: &'s [Stmt]) -> R<'s, Flow<'s>> {
        for s in stmts {
            let flow = self.stmt(s)?;
            if !matches!(flow, Flow::Normal) {
                return Ok(flow);
            }
        }
        Ok(Flow::Normal)
    }

    /// One statement. Loops and declarations run in their own functions so this recursive
    /// frame stays small in unoptimised builds.
    fn stmt_inner(&mut self, stmt: &'s Stmt) -> R<'s, Flow<'s>> {
        match stmt {
            Stmt::Expr(e) => self.expression_statement(e),
            Stmt::Decl(kind, items) => self.declaration(*kind, items),
            Stmt::If {
                branches,
                otherwise,
            } => self.if_stmt(branches, otherwise.as_deref()),
            Stmt::For {
                span,
                scope,
                init,
                test,
                update,
                body,
            } => self.for_loop(
                *span,
                scope,
                init.as_deref(),
                test.as_deref(),
                update.as_deref(),
                body,
            ),
            Stmt::ForOf {
                span,
                scope,
                target,
                iterable,
                body,
            } => self.for_of(*span, scope, target, iterable, body),
            Stmt::While { span, test, body } => self.while_loop(*span, test, body),
            Stmt::DoWhile { span, body, test } => self.do_while(*span, body, test),
            Stmt::Break => Ok(Flow::Break),
            Stmt::Continue => Ok(Flow::Continue),
            Stmt::Return(value, span) => self.return_stmt(value.as_deref(), *span),
            Stmt::Throw(e, span) => self.throw_stmt(e, *span),
            Stmt::Switch {
                scope,
                discriminant,
                cases,
            } => self.switch(scope, discriminant, cases),
            Stmt::Try {
                block,
                catch,
                finally,
            } => self.try_stmt(block, catch.as_deref(), finally.as_deref()),
            Stmt::Block(b) => self.block(b),
            Stmt::Empty => Ok(Flow::Normal),
        }
    }

    fn expression_statement(&mut self, e: &'s Node) -> R<'s, Flow<'s>> {
        let v = self.expr(e)?;
        if self.call_depth == 0 {
            self.completion = Some((v, e.span));
        }
        Ok(Flow::Normal)
    }

    fn declaration(&mut self, kind: DeclKind, items: &'s [Declarator]) -> R<'s, Flow<'s>> {
        for item in items {
            match &item.init {
                Some(init) => {
                    let v = self.expr(init)?;
                    self.set_slot(0, item.target.slot, v);
                }
                None if kind != DeclKind::Var => {
                    self.set_slot(0, item.target.slot, Value::Undefined);
                }
                None => {}
            }
        }
        Ok(Flow::Normal)
    }

    fn if_stmt(
        &mut self,
        branches: &'s [(Node, Stmt)],
        otherwise: Option<&'s Stmt>,
    ) -> R<'s, Flow<'s>> {
        for (test, body) in branches {
            if self.cond(test)? {
                return self.stmt(body);
            }
        }
        match otherwise {
            Some(s) => self.stmt(s),
            None => Ok(Flow::Normal),
        }
    }

    fn for_loop(
        &mut self,
        span: Span,
        scope: &'s Scope,
        init: Option<&'s Stmt>,
        test: Option<&'s Node>,
        update: Option<&'s Node>,
        body: &'s Stmt,
    ) -> R<'s, Flow<'s>> {
        self.enter_scope(scope)?;
        if let Some(init) = init {
            self.stmt(init)?;
        }
        loop {
            self.spend(1, span)?;
            if let Some(t) = test
                && !self.cond(t)?
            {
                break;
            }
            match self.stmt(body)? {
                Flow::Break => break,
                Flow::Return(v, s) => return Ok(Flow::Return(v, s)),
                Flow::Normal | Flow::Continue => {}
            }
            if let Some(u) = update {
                self.expr(u)?;
            }
        }
        Ok(Flow::Normal)
    }

    fn while_loop(&mut self, span: Span, test: &'s Node, body: &'s Stmt) -> R<'s, Flow<'s>> {
        loop {
            self.spend(1, span)?;
            if !self.cond(test)? {
                break;
            }
            match self.stmt(body)? {
                Flow::Break => break,
                Flow::Return(v, s) => return Ok(Flow::Return(v, s)),
                Flow::Normal | Flow::Continue => {}
            }
        }
        Ok(Flow::Normal)
    }

    fn do_while(&mut self, span: Span, body: &'s Stmt, test: &'s Node) -> R<'s, Flow<'s>> {
        loop {
            self.spend(1, span)?;
            match self.stmt(body)? {
                Flow::Break => break,
                Flow::Return(v, s) => return Ok(Flow::Return(v, s)),
                Flow::Normal | Flow::Continue => {}
            }
            if !self.cond(test)? {
                break;
            }
        }
        Ok(Flow::Normal)
    }

    fn return_stmt(&mut self, value: Option<&'s Node>, span: Span) -> R<'s, Flow<'s>> {
        let v = match value {
            Some(e) => self.expr(e)?,
            None => Value::Undefined,
        };
        Ok(Flow::Return(v, span))
    }

    fn throw_stmt(&mut self, e: &'s Node, span: Span) -> R<'s, Flow<'s>> {
        let value = self.expr(e)?;
        Err(Box::new(Throw::Value { value, span }))
    }

    fn for_of(
        &mut self,
        span: Span,
        scope: &'s Scope,
        target: &'s ForTarget,
        iterable: &'s Node,
        body: &'s Stmt,
    ) -> R<'s, Flow<'s>> {
        let it = self.expr(iterable)?;
        let it = self.prim(it, iterable.span)?;
        self.enter_scope(scope)?;
        let items: Vec<Value<'s>> = match it {
            Value::Array(h) => {
                let mut i = 0;
                loop {
                    self.spend(1, span)?;
                    let Some(&v) = self.heap.array(h).get(i) else {
                        break;
                    };
                    i += 1;
                    self.bind(target, v, span)?;
                    match self.stmt(body)? {
                        Flow::Break => break,
                        Flow::Return(v, s) => return Ok(Flow::Return(v, s)),
                        Flow::Normal | Flow::Continue => {}
                    }
                }
                return Ok(Flow::Normal);
            }
            Value::Str(s) => {
                let chars: Vec<char> = self.heap.text(s).chars().collect();
                let mut items = Vec::with_capacity(chars.len());
                for c in chars {
                    items.push(self.alloc_str(c.to_string(), span)?);
                }
                items
            }
            other => {
                return Err(type_error(
                    format!("{} is not iterable", other.type_of()),
                    iterable.span,
                ));
            }
        };
        for v in items {
            self.spend(1, span)?;
            self.bind(target, v, span)?;
            match self.stmt(body)? {
                Flow::Break => break,
                Flow::Return(v, s) => return Ok(Flow::Return(v, s)),
                Flow::Normal | Flow::Continue => {}
            }
        }
        Ok(Flow::Normal)
    }

    fn bind(&mut self, target: &'s ForTarget, v: Value<'s>, span: Span) -> R<'s, ()> {
        match target {
            ForTarget::Decl(_, b) => {
                self.set_slot(0, b.slot, v);
                Ok(())
            }
            ForTarget::Place(node) => self.store(node, v, span),
        }
    }

    fn switch(
        &mut self,
        scope: &'s Scope,
        discriminant: &'s Node,
        cases: &'s [Case],
    ) -> R<'s, Flow<'s>> {
        let d = self.expr(discriminant)?;
        let d = self.prim(d, discriminant.span)?;
        self.enter_scope(scope)?;
        let mut start = None;
        for (i, case) in cases.iter().enumerate() {
            if let Some(test) = &case.test {
                let v = self.expr(test)?;
                let v = self.prim(v, test.span)?;
                self.read_str(v, test.span)?;
                if self.strict_eq(d, v) {
                    start = Some(i);
                    break;
                }
            }
        }
        let Some(start) = start.or_else(|| cases.iter().position(|c| c.test.is_none())) else {
            return Ok(Flow::Normal);
        };
        for case in cases.iter().skip(start) {
            match self.stmts(&case.body)? {
                Flow::Normal => {}
                Flow::Break => return Ok(Flow::Normal),
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    fn try_stmt(
        &mut self,
        block: &'s Block,
        catch: Option<&'s Catch>,
        finally: Option<&'s Block>,
    ) -> R<'s, Flow<'s>> {
        let mut outcome = self.block(block);
        if let Some(c) = catch
            && let Err(e) = &outcome
            && !matches!(**e, Throw::Fatal { .. })
        {
            let Err(e) = std::mem::replace(&mut outcome, Ok(Flow::Normal)) else {
                return outcome;
            };
            let v = self.thrown_value(*e)?;
            if let Some(p) = &c.param {
                self.set_slot(0, p.slot, v);
            }
            outcome = self.block(&c.block);
        }
        if let Some(f) = finally {
            if matches!(&outcome, Err(e) if matches!(**e, Throw::Fatal { .. })) {
                return outcome;
            }
            match self.block(f)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        outcome
    }

    /// The value a `catch` clause receives: an `{name, message}` object for a runtime error.
    fn thrown_value(&mut self, t: Throw<'s>) -> R<'s, Value<'s>> {
        match t {
            Throw::Value { value, .. } => Ok(value),
            Throw::Error {
                name,
                message,
                span,
            } => {
                let message = self.alloc_str(message, span)?;
                self.alloc_object(
                    vec![
                        (Str::Lit("name"), Value::lit(name)),
                        (Str::Lit("message"), message),
                    ],
                    span,
                )
            }
            Throw::Fatal { message, span } => Err(Box::new(Throw::Fatal { message, span })),
        }
    }

    // ---- frames and variables ----

    fn frame_up(&self, depth: u16) -> u32 {
        let mut f = self.frame;
        for _ in 0..depth {
            f = self
                .heap
                .frames
                .get(f as usize)
                .and_then(|fr| fr.parent)
                .unwrap_or(f);
        }
        f
    }

    fn load(&self, depth: u16, slot: u32) -> Value<'s> {
        let f = self.frame_up(depth);
        self.heap
            .frames
            .get(f as usize)
            .and_then(|fr| fr.slots.get(slot as usize))
            .copied()
            .unwrap_or(Value::Undefined)
    }

    fn set_slot(&mut self, depth: u16, slot: u32, v: Value<'s>) {
        let f = self.frame_up(depth);
        if let Some(s) = self
            .heap
            .frames
            .get_mut(f as usize)
            .and_then(|fr| fr.slots.get_mut(slot as usize))
        {
            *s = v;
        }
    }

    fn read_ident(&mut self, id: &'s Ident, span: Span) -> R<'s, Value<'s>> {
        match id.res {
            Res::Local {
                depth, slot, mode, ..
            } => {
                let v = self.load(depth, slot);
                if let Value::Uninit = v {
                    return Err(reference_error(
                        if mode == Mode::Implicit {
                            format!("{} is not defined", id.name)
                        } else {
                            format!("Cannot access '{}' before initialization", id.name)
                        },
                        span,
                    ));
                }
                Ok(v)
            }
            Res::Global(g) => self.global(g, &id.name, span),
            Res::Pending => Err(reference_error(format!("{} is not defined", id.name), span)),
        }
    }

    fn write_ident(&mut self, id: &'s Ident, v: Value<'s>, span: Span) -> R<'s, ()> {
        match id.res {
            Res::Local {
                depth, slot, mode, ..
            } => {
                match mode {
                    Mode::Const => {
                        return Err(type_error("Assignment to constant variable.", span));
                    }
                    Mode::Let if matches!(self.load(depth, slot), Value::Uninit) => {
                        return Err(reference_error(
                            format!("Cannot access '{}' before initialization", id.name),
                            span,
                        ));
                    }
                    _ => {}
                }
                self.set_slot(depth, slot, v);
                Ok(())
            }
            Res::Global(_) | Res::Pending => Err(type_error(
                format!(
                    "'{}' is read-only; declare it with var, let or const",
                    id.name
                ),
                span,
            )),
        }
    }

    fn global(&mut self, g: Global, name: &str, span: Span) -> R<'s, Value<'s>> {
        Ok(match g {
            Global::Value => self.value_global(span)?,
            Global::Time => Value::Num(self.time(span)?),
            Global::Frame => {
                let fps = self.comp_fps(None, span)?;
                Value::Num(self.time(span)? * fps)
            }
            Global::ThisProperty => Value::Property(self.this_prop()),
            Global::ThisLayer => Value::Layer(self.this_layer()),
            Global::ThisComp => Value::Comp(self.this_comp()),
            Global::ColorDepth => Value::Num(8.0),
            Global::NaN => Value::Num(f64::NAN),
            Global::Infinity => Value::Num(f64::INFINITY),
            Global::Undefined => Value::Undefined,
            Global::Ns(ns) => Value::Ns(ns),
            Global::Fn(b) => Value::Builtin(b),
            Global::LayerMember(atom) => {
                let layer = Value::Layer(self.this_layer());
                self.get_member(layer, Some(atom), atom.name(), span)?
            }
            Global::PropMember(atom) => {
                let prop = Value::Property(self.this_prop());
                self.get_member(prop, Some(atom), atom.name(), span)?
            }
            Global::Forbidden => {
                return Err(reference_error(
                    format!("{name} is not available in expressions"),
                    span,
                ));
            }
        })
    }

    // ---- allocation ----

    pub fn alloc_array(&mut self, items: Vec<Value<'s>>, span: Span) -> R<'s, Value<'s>> {
        if items.len() > MAX_ARRAY {
            return Err(range_error("Invalid array length", span));
        }
        self.spend(1 + items.len() as u64, span)?;
        Ok(Value::Array(self.heap.push_array(items)))
    }

    pub fn alloc_nums(&mut self, items: &[f64], span: Span) -> R<'s, Value<'s>> {
        self.alloc_array(items.iter().map(|&x| Value::Num(x)).collect(), span)
    }

    pub fn alloc_object(
        &mut self,
        entries: Vec<(Str<'s>, Value<'s>)>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        self.spend(1 + entries.len() as u64, span)?;
        Ok(Value::Object(self.heap.push_object(entries)))
    }

    pub fn alloc_str(&mut self, text: String, span: Span) -> R<'s, Value<'s>> {
        if text.len() > MAX_STRING && utf16_len(&text) > MAX_STRING {
            return Err(range_error("Invalid string length", span));
        }
        self.spend(1 + text.len() as u64 / 16, span)?;
        Ok(Value::Str(self.heap.push_string(text)))
    }

    /// Checks that a string of `len` UTF-16 units may be built, before building it.
    pub fn check_len(&self, len: usize, span: Span) -> R<'s, ()> {
        if len > MAX_STRING {
            Err(range_error("Invalid string length", span))
        } else {
            Ok(())
        }
    }

    fn closure(&mut self, def: &'s FunctionDef, span: Span) -> R<'s, Value<'s>> {
        self.spend(1, span)?;
        if let Some(f) = self.heap.frames.get_mut(self.frame as usize) {
            f.captured = true;
        }
        let h = self.heap.push_closure(Closure {
            def,
            env: self.frame,
        });
        Ok(Value::Function(h))
    }

    // ---- expressions ----

    pub fn expr(&mut self, node: &'s Node) -> R<'s, Value<'s>> {
        self.spend(1, node.span)?;
        self.native_depth += 1;
        let r = if self.native_depth > MAX_NATIVE_DEPTH {
            Err(fatal(STACK_MESSAGE, node.span))
        } else {
            self.expr_inner(node)
        };
        self.native_depth -= 1;
        r
    }

    /// Runs a node whose unoptimised frames are about twice an ordinary node's (calls and
    /// assignments) at one extra level of native depth, so the depth cap bounds stack use.
    fn heavy(&mut self, f: impl FnOnce(&mut Self) -> R<'s, Value<'s>>) -> R<'s, Value<'s>> {
        self.native_depth += 1;
        let r = f(self);
        self.native_depth -= 1;
        r
    }

    fn expr_inner(&mut self, node: &'s Node) -> R<'s, Value<'s>> {
        let span = node.span;
        match &node.kind {
            Expr::Num(x) => Ok(Value::Num(*x)),
            Expr::Str(s) => Ok(Value::lit(s)),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::Ident(id) => self.read_ident(id, span),
            Expr::Array(items) => self.array_literal(items, span),
            Expr::Object(props) => self.object_literal(props, span),
            Expr::Function(def) => self.closure(def, span),
            Expr::Unary(op, a) => self.unary(*op, a, span),
            Expr::Update {
                increment,
                prefix,
                target,
            } => self.update(*increment, *prefix, target, span),
            Expr::Binary(first, rest) => self.binary_chain(first, rest),
            Expr::Logical(first, rest) => self.logical_chain(first, rest),
            Expr::Conditional(test, yes, no) => {
                if self.cond(test)? {
                    self.expr(yes)
                } else {
                    self.expr(no)
                }
            }
            Expr::Assign { op, target, value } => {
                self.heavy(|ev| ev.assign(*op, target, value, span))
            }
            Expr::Member { object, name, atom } => {
                let o = self.expr(object)?;
                self.get_member(o, *atom, name, span)
            }
            Expr::Index { object, index } => {
                let o = self.expr(object)?;
                let k = self.expr(index)?;
                self.get_index(o, k, span)
            }
            Expr::Call { callee, args } => self.heavy(|ev| ev.call(callee, args, span)),
            Expr::Sequence(items) => {
                let mut last = Value::Undefined;
                for item in items {
                    last = self.expr(item)?;
                }
                Ok(last)
            }
        }
    }

    fn array_literal(&mut self, items: &'s [Option<Node>], span: Span) -> R<'s, Value<'s>> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let v = match item {
                Some(n) => {
                    let v = self.expr(n)?;
                    self.prim(v, n.span)?
                }
                None => Value::Undefined,
            };
            out.push(v);
        }
        self.alloc_array(out, span)
    }

    fn object_literal(&mut self, props: &'s [(String, Node)], span: Span) -> R<'s, Value<'s>> {
        let h = match self.alloc_object(Vec::with_capacity(props.len()), span)? {
            Value::Object(h) => h,
            _ => return Ok(Value::Undefined),
        };
        for (key, node) in props {
            let v = self.expr(node)?;
            self.spend(self.heap.key_cost(h, key), span)?;
            self.heap.set_key(h, Str::Lit(key), v);
        }
        Ok(Value::Object(h))
    }

    pub fn cond(&mut self, node: &'s Node) -> R<'s, bool> {
        let v = self.expr(node)?;
        let v = self.prim(v, node.span)?;
        Ok(truthy(&self.heap, v))
    }

    fn unary(&mut self, op: UnaryOp, operand: &'s Node, span: Span) -> R<'s, Value<'s>> {
        if op == UnaryOp::TypeOf
            && let Expr::Ident(Ident {
                res: Res::Local { depth, slot, .. },
                ..
            }) = operand.kind
            && matches!(self.load(depth, slot), Value::Uninit)
        {
            return Ok(Value::lit("undefined"));
        }
        let v = self.expr(operand)?;
        if op == UnaryOp::TypeOf {
            return Ok(Value::lit(v.type_of()));
        }
        let v = self.prim(v, operand.span)?;
        if matches!(op, UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot) {
            self.read_str(v, operand.span)?;
        }
        Ok(match op {
            UnaryOp::Not => Value::Bool(!truthy(&self.heap, v)),
            UnaryOp::Neg => match v {
                Value::Array(h) => {
                    let nums = self.numbers(h, span)?;
                    let neg: Vec<f64> = nums.iter().map(|x| -x).collect();
                    self.alloc_nums(&neg, span)?
                }
                other => Value::Num(-to_number(&self.heap, other)),
            },
            UnaryOp::Plus => Value::Num(to_number(&self.heap, v)),
            UnaryOp::BitNot => Value::Num(f64::from(!to_int32(to_number(&self.heap, v)))),
            UnaryOp::Void | UnaryOp::TypeOf => Value::Undefined,
        })
    }

    fn binary_chain(&mut self, first: &'s Node, rest: &'s [(BinaryOp, Node)]) -> R<'s, Value<'s>> {
        let mut acc = self.expr(first)?;
        for (op, rhs) in rest {
            let r = self.expr(rhs)?;
            acc = self.binary(*op, acc, r, first.span.to(rhs.span))?;
        }
        Ok(acc)
    }

    fn logical_chain(
        &mut self,
        first: &'s Node,
        rest: &'s [(LogicalOp, Node)],
    ) -> R<'s, Value<'s>> {
        let mut acc = self.expr(first)?;
        for (op, rhs) in rest {
            let p = self.prim(acc, first.span)?;
            let take_rhs = match op {
                LogicalOp::And => truthy(&self.heap, p),
                LogicalOp::Or => !truthy(&self.heap, p),
                LogicalOp::Nullish => matches!(p, Value::Undefined | Value::Null),
            };
            if take_rhs {
                acc = self.expr(rhs)?;
            }
        }
        Ok(acc)
    }

    fn assign(
        &mut self,
        op: Option<BinaryOp>,
        target: &'s Node,
        value: &'s Node,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match &target.kind {
            Expr::Ident(id) => {
                let v = match op {
                    None => self.expr(value)?,
                    Some(op) => {
                        let cur = self.read_ident(id, target.span)?;
                        let rhs = self.expr(value)?;
                        self.binary(op, cur, rhs, span)?
                    }
                };
                self.write_ident(id, v, target.span)?;
                Ok(v)
            }
            Expr::Member { object, name, atom } => {
                let o = self.expr(object)?;
                let v = match op {
                    None => self.expr(value)?,
                    Some(op) => {
                        let cur = self.get_member(o, *atom, name, span)?;
                        let rhs = self.expr(value)?;
                        self.binary(op, cur, rhs, span)?
                    }
                };
                self.set_key(o, Str::Lit(name), v, span)?;
                Ok(v)
            }
            Expr::Index { object, index } => {
                let o = self.expr(object)?;
                let k = self.expr(index)?;
                let v = match op {
                    None => self.expr(value)?,
                    Some(op) => {
                        let cur = self.get_index(o, k, span)?;
                        let rhs = self.expr(value)?;
                        self.binary(op, cur, rhs, span)?
                    }
                };
                self.set_index(o, k, v, span)?;
                Ok(v)
            }
            _ => Err(reference_error(
                "Invalid left-hand side in assignment",
                span,
            )),
        }
    }

    /// Stores an already computed value into a place (`for (x of ...)`).
    fn store(&mut self, target: &'s Node, v: Value<'s>, span: Span) -> R<'s, ()> {
        match &target.kind {
            Expr::Ident(id) => self.write_ident(id, v, target.span),
            Expr::Member { object, name, .. } => {
                let o = self.expr(object)?;
                self.set_key(o, Str::Lit(name), v, span)
            }
            Expr::Index { object, index } => {
                let o = self.expr(object)?;
                let k = self.expr(index)?;
                self.set_index(o, k, v, span)
            }
            _ => Err(reference_error(
                "Invalid left-hand side in assignment",
                span,
            )),
        }
    }

    fn update(
        &mut self,
        increment: bool,
        prefix: bool,
        target: &'s Node,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let delta = if increment { 1.0 } else { -1.0 };
        let (old, new) = match &target.kind {
            Expr::Ident(id) => {
                let cur = self.read_ident(id, target.span)?;
                let cur = self.prim(cur, span)?;
                self.read_str(cur, span)?;
                let n = to_number(&self.heap, cur);
                self.write_ident(id, Value::Num(n + delta), target.span)?;
                (n, n + delta)
            }
            Expr::Member { object, name, atom } => {
                let o = self.expr(object)?;
                let cur = self.get_member(o, *atom, name, span)?;
                let cur = self.prim(cur, span)?;
                self.read_str(cur, span)?;
                let n = to_number(&self.heap, cur);
                self.set_key(o, Str::Lit(name), Value::Num(n + delta), span)?;
                (n, n + delta)
            }
            Expr::Index { object, index } => {
                let o = self.expr(object)?;
                let k = self.expr(index)?;
                let cur = self.get_index(o, k, span)?;
                let cur = self.prim(cur, span)?;
                self.read_str(cur, span)?;
                let n = to_number(&self.heap, cur);
                self.set_index(o, k, Value::Num(n + delta), span)?;
                (n, n + delta)
            }
            _ => return Err(reference_error("Invalid left-hand side expression", span)),
        };
        Ok(Value::Num(if prefix { new } else { old }))
    }

    // ---- members ----

    pub fn get_member(
        &mut self,
        o: Value<'s>,
        atom: Option<Atom>,
        name: &str,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match o {
            Value::Undefined | Value::Uninit | Value::Null => Err(type_error(
                format!(
                    "Cannot read properties of {} (reading '{name}')",
                    if matches!(o, Value::Null) {
                        "null"
                    } else {
                        "undefined"
                    }
                ),
                span,
            )),
            Value::Object(h) => {
                self.spend(self.heap.key_cost(h, name), span)?;
                Ok(self.heap.get_key(h, name).unwrap_or(Value::Undefined))
            }
            Value::Array(h) => Ok(if atom == Some(Atom::Length) {
                Value::Num(self.heap.array(h).len() as f64)
            } else {
                Value::Undefined
            }),
            Value::Str(s) => Ok(if atom == Some(Atom::Length) {
                self.read_str(o, span)?;
                Value::Num(utf16_len(self.heap.text(s)) as f64)
            } else {
                Value::Undefined
            }),
            Value::Ns(ns) => Ok(namespace_member(ns, atom)),
            Value::Layer(_)
            | Value::Comp(_)
            | Value::Property(_)
            | Value::Effect(_)
            | Value::Group(..) => self.host_member(o, atom, name, span),
            Value::Bool(_) | Value::Num(_) | Value::Function(_) | Value::Builtin(_) => {
                Ok(Value::Undefined)
            }
        }
    }

    pub fn key_string(&mut self, k: Value<'s>, span: Span) -> R<'s, String> {
        match k {
            Value::Str(s) => Ok(self.heap.text(s).to_owned()),
            Value::Num(x) => Ok(number_to_string(x)),
            other => self.stringify(other, span),
        }
    }

    pub fn get_index(&mut self, o: Value<'s>, k: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let k = self.prim(k, span)?;
        self.read_str(k, span)?;
        match (o, k) {
            (Value::Array(h), Value::Num(i)) => Ok(array_index(i)
                .and_then(|i| self.heap.array(h).get(i).copied())
                .unwrap_or(Value::Undefined)),
            (Value::Str(s), Value::Num(i)) => {
                let Some(i) = array_index(i) else {
                    return Ok(Value::Undefined);
                };
                self.read_str(o, span)?;
                let text = self.heap.text(s);
                let unit = if text.is_ascii() {
                    text.as_bytes().get(i).map(|&b| u16::from(b))
                } else {
                    text.encode_utf16().nth(i)
                };
                match unit {
                    Some(u) => self.alloc_str(from_units(&[u]), span),
                    None => Ok(Value::Undefined),
                }
            }
            (Value::Property(_), _) => {
                let v = self.prim(o, span)?;
                self.get_index(v, k, span)
            }
            (Value::Undefined | Value::Uninit | Value::Null, _) => {
                let key = self.key_string(k, span)?;
                self.get_member(o, None, &key, span)
            }
            (Value::Array(h), Value::Str(s)) if self.heap.text(s).parse::<usize>().is_ok() => {
                let i = self.heap.text(s).parse::<usize>().unwrap_or(usize::MAX);
                Ok(self
                    .heap
                    .array(h)
                    .get(i)
                    .copied()
                    .unwrap_or(Value::Undefined))
            }
            _ => {
                let key = self.key_string(k, span)?;
                self.get_member(o, Atom::from_name(&key), &key, span)
            }
        }
    }

    pub fn set_key(&mut self, o: Value<'s>, key: Str<'s>, v: Value<'s>, span: Span) -> R<'s, ()> {
        match o {
            Value::Object(h) => {
                self.spend(1 + self.heap.key_cost(h, self.heap.text(key)), span)?;
                self.heap.set_key(h, key, v);
                Ok(())
            }
            Value::Array(h) => {
                let name = self.heap.text(key);
                if name == "length" {
                    let n = self.prim(v, span)?;
                    self.read_str(n, span)?;
                    let n = to_number(&self.heap, n);
                    let Some(len) = array_index(n) else {
                        return Err(range_error("Invalid array length", span));
                    };
                    return self.resize(h, len, span);
                }
                match name.parse::<usize>() {
                    Ok(i) => self.array_set(h, i as f64, v, span),
                    Err(_) => Err(type_error(
                        format!("cannot set property '{name}' on an array"),
                        span,
                    )),
                }
            }
            Value::Undefined | Value::Uninit | Value::Null => Err(type_error(
                format!(
                    "Cannot set properties of {} (setting '{}')",
                    if matches!(o, Value::Null) {
                        "null"
                    } else {
                        "undefined"
                    },
                    self.heap.text(key)
                ),
                span,
            )),
            Value::Layer(_)
            | Value::Comp(_)
            | Value::Property(_)
            | Value::Effect(_)
            | Value::Group(..) => Err(type_error(
                format!(
                    "cannot assign to '{}': layers, compositions and properties are read-only in expressions",
                    self.heap.text(key)
                ),
                span,
            )),
            other => Err(type_error(
                format!(
                    "cannot set property '{}' on a {}",
                    self.heap.text(key),
                    other.type_of()
                ),
                span,
            )),
        }
    }

    pub fn set_index(&mut self, o: Value<'s>, k: Value<'s>, v: Value<'s>, span: Span) -> R<'s, ()> {
        let k = self.prim(k, span)?;
        self.read_str(k, span)?;
        match (o, k) {
            (Value::Array(h), Value::Num(i)) => self.array_set(h, i, v, span),
            (_, Value::Str(s)) => self.set_key(o, s, v, span),
            _ => {
                let key = self.key_string(k, span)?;
                let key = self.heap.push_string(key);
                self.set_key(o, key, v, span)
            }
        }
    }

    fn array_set(&mut self, h: u32, i: f64, v: Value<'s>, span: Span) -> R<'s, ()> {
        let Some(i) = array_index(i) else {
            return Err(type_error(
                format!("invalid array index {}", number_to_string(i)),
                span,
            ));
        };
        if i >= self.heap.array(h).len() {
            self.resize(h, i + 1, span)?;
        }
        if let Some(slot) = self.heap.array_mut(h).and_then(|a| a.get_mut(i)) {
            *slot = v;
        }
        Ok(())
    }

    pub fn resize(&mut self, h: u32, len: usize, span: Span) -> R<'s, ()> {
        if len > MAX_ARRAY {
            return Err(range_error("Invalid array length", span));
        }
        let old = self.heap.array(h).len();
        if len > old {
            self.spend((len - old) as u64, span)?;
        }
        if let Some(a) = self.heap.array_mut(h) {
            a.resize(len, Value::Undefined);
        }
        Ok(())
    }

    // ---- calls ----

    fn args(&mut self, nodes: &'s [Node]) -> R<'s, Args<'s>> {
        let mut args = Args::new();
        for n in nodes {
            let v = self.expr(n)?;
            args.push(v);
        }
        Ok(args)
    }

    /// Reads every property object among the arguments (builtins take values), and spends for
    /// the string arguments, which a builtin may read through.
    pub fn prim_args(&mut self, args: &mut Args<'s>, span: Span) -> R<'s, ()> {
        for i in 0..args.len() {
            if let Some(Value::Property(_)) = args.as_slice().get(i) {
                let v = self.prim(args.get(i), span)?;
                if let Some(slot) = args.as_mut_slice().get_mut(i) {
                    *slot = v;
                }
            }
            self.read_str(args.get(i), span)?;
        }
        Ok(())
    }

    /// A call: the callee is resolved first, then the arguments are evaluated once, then the
    /// call is dispatched (one `Args` per call keeps this recursive frame small).
    fn call(&mut self, callee: &'s Node, args: &'s [Node], span: Span) -> R<'s, Value<'s>> {
        let target = self.call_target(callee)?;
        let argv = self.args(args)?;
        match target {
            Target::Method { recv, atom, name } => match name {
                Str::Lit(name) => self.call_method(recv, atom, name, argv, span),
                Str::Heap(_) => {
                    let name = self.heap.text(name).to_owned();
                    self.call_method(recv, atom, &name, argv, span)
                }
            },
            Target::Builtin(b) => self.call_builtin(b, argv, span),
            Target::Value(f) => self.call_value(f, argv, span),
        }
    }

    fn call_target(&mut self, callee: &'s Node) -> R<'s, Target<'s>> {
        Ok(match &callee.kind {
            Expr::Member { object, name, atom } => Target::Method {
                recv: self.expr(object)?,
                atom: *atom,
                name: Str::Lit(name),
            },
            Expr::Index { object, index } => {
                let recv = self.expr(object)?;
                let key = self.expr(index)?;
                match key {
                    Value::Str(name) => Target::Method {
                        recv,
                        atom: Atom::from_name(self.heap.text(name)),
                        name,
                    },
                    _ => Target::Value(self.get_index(recv, key, callee.span)?),
                }
            }
            Expr::Ident(Ident {
                res: Res::Global(g),
                name,
            }) => match *g {
                Global::Fn(b) => Target::Builtin(b),
                Global::LayerMember(atom) => Target::Method {
                    recv: Value::Layer(self.this_layer()),
                    atom: Some(atom),
                    name: Str::Lit(atom.name()),
                },
                Global::PropMember(atom) => Target::Method {
                    recv: Value::Property(self.this_prop()),
                    atom: Some(atom),
                    name: Str::Lit(atom.name()),
                },
                other => Target::Value(self.global(other, name, callee.span)?),
            },
            _ => Target::Value(self.expr(callee)?),
        })
    }

    pub fn call_method(
        &mut self,
        recv: Value<'s>,
        atom: Option<Atom>,
        name: &str,
        mut args: Args<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        match recv {
            Value::Object(h) => {
                self.spend(self.heap.key_cost(h, name), span)?;
                match self.heap.get_key(h, name) {
                    Some(f) => self.call_value(f, args, span),
                    None => Err(type_error(format!("{name} is not a function"), span)),
                }
            }
            Value::Array(h) => self.array_method(h, atom, name, args, span),
            Value::Str(s) => {
                self.prim_args(&mut args, span)?;
                self.string_method(s, atom, name, &args, span)
            }
            Value::Num(x) => {
                self.prim_args(&mut args, span)?;
                self.number_method(x, atom, name, &args, span)
            }
            Value::Bool(b) if atom == Some(Atom::ToString) => {
                Ok(Value::lit(if b { "true" } else { "false" }))
            }
            Value::Ns(ns) => {
                let f = namespace_member(ns, atom);
                if matches!(f, Value::Undefined) {
                    return Err(type_error(format!("{name} is not a function"), span));
                }
                self.call_value(f, args, span)
            }
            Value::Layer(_)
            | Value::Comp(_)
            | Value::Property(_)
            | Value::Effect(_)
            | Value::Group(..) => {
                self.prim_args(&mut args, span)?;
                self.host_method(recv, atom, name, &args, span)
            }
            Value::Undefined | Value::Uninit | Value::Null => Err(type_error(
                format!(
                    "Cannot read properties of {} (reading '{name}')",
                    if matches!(recv, Value::Null) {
                        "null"
                    } else {
                        "undefined"
                    }
                ),
                span,
            )),
            _ => Err(type_error(format!("{name} is not a function"), span)),
        }
    }

    pub fn call_value(&mut self, f: Value<'s>, mut args: Args<'s>, span: Span) -> R<'s, Value<'s>> {
        match f {
            Value::Function(h) => self.call_closure(h, args.as_slice(), span),
            Value::Builtin(b) => self.call_builtin(b, args, span),
            Value::Effect(h) => {
                self.prim_args(&mut args, span)?;
                self.effect_param(h, args.get(0), span)
            }
            Value::Layer(h) => {
                self.prim_args(&mut args, span)?;
                self.layer_property(h, args.get(0), span)
            }
            other => Err(type_error(
                format!("{} is not a function", other.type_of()),
                span,
            )),
        }
    }

    pub fn call_closure(&mut self, h: u32, args: &[Value<'s>], span: Span) -> R<'s, Value<'s>> {
        let Some(closure) = self.heap.closures.get(h as usize) else {
            return Err(type_error("not a function", span));
        };
        let (def, env) = (closure.def, closure.env);
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(fatal(STACK_MESSAGE, span));
        }
        self.spend(1 + u64::from(def.num_slots), span)?;
        let frame = self.heap.new_frame(def.num_slots, Some(env));
        let caller = self.frame;
        self.frame = frame;
        self.call_depth += 1;
        for (i, p) in def.params.iter().enumerate() {
            let v = args.get(i).copied().unwrap_or(Value::Undefined);
            self.set_slot(0, p.slot, v);
        }
        if let Some(slot) = def.self_slot {
            self.set_slot(0, slot, Value::Function(h));
        }
        let result = self.function_body(def);
        self.call_depth -= 1;
        self.frame = caller;
        self.heap.release_frame(frame);
        result
    }

    fn function_body(&mut self, def: &'s FunctionDef) -> R<'s, Value<'s>> {
        self.enter_scope(&def.scope)?;
        match &def.body {
            FnBody::Block(stmts) => match self.stmts(stmts)? {
                Flow::Return(v, _) => Ok(v),
                _ => Ok(Value::Undefined),
            },
            FnBody::Expr(e) => self.expr(e),
        }
    }

    // ---- conversions ----

    /// A property object read as its value at the current time; anything else as is.
    pub fn prim(&mut self, v: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        match v {
            Value::Property(h) => self.property_now(h, span),
            other => Ok(other),
        }
    }

    /// JavaScript's ToString, charged per character built.
    pub fn stringify(&mut self, v: Value<'s>, span: Span) -> R<'s, String> {
        let mut out = String::new();
        let mut stack = Vec::new();
        self.write_str(v, &mut out, &mut stack, span)?;
        Ok(out)
    }

    fn write_str(
        &mut self,
        v: Value<'s>,
        out: &mut String,
        stack: &mut Vec<u32>,
        span: Span,
    ) -> R<'s, ()> {
        match v {
            Value::Uninit | Value::Undefined => out.push_str("undefined"),
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if b { "true" } else { "false" }),
            Value::Num(x) => out.push_str(&number_to_string(x)),
            Value::Str(s) => out.push_str(self.heap.text(s)),
            Value::Array(h) => {
                // A cycle or a nesting past 64 levels prints as empty, as a cycle does in JS.
                if stack.contains(&h) || stack.len() >= 64 {
                    return Ok(());
                }
                stack.push(h);
                let len = self.heap.array(h).len();
                for i in 0..len {
                    if i > 0 {
                        out.push(',');
                    }
                    let item = self
                        .heap
                        .array(h)
                        .get(i)
                        .copied()
                        .unwrap_or(Value::Undefined);
                    match item {
                        Value::Undefined | Value::Null | Value::Uninit => {}
                        Value::Property(_) => {
                            let p = self.prim(item, span)?;
                            self.write_str(p, out, stack, span)?;
                        }
                        other => self.write_str(other, out, stack, span)?,
                    }
                    self.spend(1, span)?;
                    self.check_len(out.len() / 2, span)?;
                }
                stack.pop();
            }
            Value::Object(_) => out.push_str("[object Object]"),
            Value::Function(_) | Value::Builtin(_) => out.push_str("function () { [code] }"),
            Value::Ns(Ns::Math) => out.push_str("[object Math]"),
            Value::Ns(_) => out.push_str("function () { [native code] }"),
            Value::Layer(_) => out.push_str("[object Layer]"),
            Value::Comp(_) => out.push_str("[object Comp]"),
            Value::Effect(_) => out.push_str("[object Effect]"),
            Value::Group(..) => out.push_str("[object Group]"),
            Value::Property(_) => {
                let p = self.prim(v, span)?;
                return self.write_str(p, out, stack, span);
            }
        }
        self.spend(out.len() as u64 / 64, span)?;
        self.check_len(out.len(), span)
    }

    /// Numbers of an array for vector math (property objects read, others as `Number(x)`).
    pub fn numbers(&mut self, h: u32, span: Span) -> R<'s, Vec<f64>> {
        let len = self.heap.array(h).len();
        self.spend(len as u64, span)?;
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let v = self
                .heap
                .array(h)
                .get(i)
                .copied()
                .unwrap_or(Value::Undefined);
            let v = self.prim(v, span)?;
            self.read_str(v, span)?;
            out.push(to_number(&self.heap, v));
        }
        Ok(out)
    }

    pub fn strict_eq(&self, a: Value<'s>, b: Value<'s>) -> bool {
        match (a, b) {
            (Value::Num(x), Value::Num(y)) => x == y,
            (Value::Str(x), Value::Str(y)) => self.heap.text(x) == self.heap.text(y),
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Undefined | Value::Uninit, Value::Undefined | Value::Uninit)
            | (Value::Null, Value::Null) => true,
            (Value::Array(x), Value::Array(y))
            | (Value::Object(x), Value::Object(y))
            | (Value::Function(x), Value::Function(y))
            | (Value::Effect(x), Value::Effect(y))
            | (Value::Property(x), Value::Property(y)) => x == y,
            (Value::Builtin(x), Value::Builtin(y)) => x == y,
            (Value::Ns(x), Value::Ns(y)) => x == y,
            (Value::Layer(x), Value::Layer(y)) | (Value::Group(_, x), Value::Group(_, y)) => {
                self.heap.layers.get(x as usize) == self.heap.layers.get(y as usize)
            }
            (Value::Comp(x), Value::Comp(y)) => {
                self.heap.comps.get(x as usize) == self.heap.comps.get(y as usize)
            }
            _ => false,
        }
    }

    pub fn loose_eq(&mut self, a: Value<'s>, b: Value<'s>, span: Span) -> R<'s, bool> {
        Ok(match (a, b) {
            (
                Value::Undefined | Value::Uninit | Value::Null,
                Value::Undefined | Value::Uninit | Value::Null,
            ) => true,
            (Value::Undefined | Value::Uninit | Value::Null, _)
            | (_, Value::Undefined | Value::Uninit | Value::Null) => false,
            (Value::Num(_), Value::Str(_) | Value::Bool(_))
            | (Value::Str(_) | Value::Bool(_), Value::Num(_))
            | (Value::Bool(_), Value::Str(_))
            | (Value::Str(_), Value::Bool(_)) => {
                to_number(&self.heap, a) == to_number(&self.heap, b)
            }
            (Value::Array(_), Value::Num(_) | Value::Str(_) | Value::Bool(_)) => {
                let s = self.stringify(a, span)?;
                let s = self.alloc_str(s, span)?;
                return self.loose_eq(s, b, span);
            }
            (Value::Num(_) | Value::Str(_) | Value::Bool(_), Value::Array(_)) => {
                return self.loose_eq(b, a, span);
            }
            _ => self.strict_eq(a, b),
        })
    }

    pub fn binary(
        &mut self,
        op: BinaryOp,
        a: Value<'s>,
        b: Value<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let a = self.prim(a, span)?;
        let b = self.prim(b, span)?;
        if let (Value::Num(x), Value::Num(y)) = (a, b)
            && let Some(v) = number_op(op, x, y)
        {
            return Ok(v);
        }
        use BinaryOp as B;
        // Comparing a string or converting it to a number reads all of it; concatenation instead
        // spends for the string it builds.
        if op != B::Add {
            self.read_str(a, span)?;
            self.read_str(b, span)?;
        }
        match op {
            B::Add => self.add(a, b, span),
            B::Sub | B::Mul | B::Div => self.vector_op(op, a, b, span),
            B::Rem | B::Pow => {
                if matches!(a, Value::Array(_)) || matches!(b, Value::Array(_)) {
                    return Err(type_error(
                        format!(
                            "the {} operator does not take arrays",
                            if op == B::Rem { "%" } else { "**" }
                        ),
                        span,
                    ));
                }
                let (x, y) = (to_number(&self.heap, a), to_number(&self.heap, b));
                Ok(number_op(op, x, y).unwrap_or(Value::Num(f64::NAN)))
            }
            B::Eq => Ok(Value::Bool(self.loose_eq(a, b, span)?)),
            B::Ne => Ok(Value::Bool(!self.loose_eq(a, b, span)?)),
            B::StrictEq => Ok(Value::Bool(self.strict_eq(a, b))),
            B::StrictNe => Ok(Value::Bool(!self.strict_eq(a, b))),
            B::Lt | B::Le | B::Gt | B::Ge => self.compare(op, a, b, span),
            B::BitAnd | B::BitOr | B::BitXor | B::Shl | B::Shr | B::UShr => {
                let (x, y) = (to_number(&self.heap, a), to_number(&self.heap, b));
                Ok(number_op(op, x, y).unwrap_or(Value::Num(f64::NAN)))
            }
        }
    }

    fn add(&mut self, a: Value<'s>, b: Value<'s>, span: Span) -> R<'s, Value<'s>> {
        let objectish = |v: Value<'s>| {
            !matches!(
                v,
                Value::Undefined
                    | Value::Uninit
                    | Value::Null
                    | Value::Bool(_)
                    | Value::Num(_)
                    | Value::Array(_)
            )
        };
        match (a, b) {
            (Value::Str(_), _) | (_, Value::Str(_)) => {
                let mut s = self.stringify(a, span)?;
                let t = self.stringify(b, span)?;
                self.check_len(utf16_len(&s) + utf16_len(&t), span)?;
                s.push_str(&t);
                self.alloc_str(s, span)
            }
            (Value::Array(x), Value::Array(y)) => {
                let (x, y) = (self.numbers(x, span)?, self.numbers(y, span)?);
                let sum = zip_padded(&x, &y, |p, q| p + q);
                self.alloc_nums(&sum, span)
            }
            (Value::Array(_), other) | (other, Value::Array(_)) if !objectish(other) => {
                Err(type_error(
                    format!(
                        "cannot add an array and a {}; add arrays of numbers component by component",
                        other.type_of()
                    ),
                    span,
                ))
            }
            _ if objectish(a) || objectish(b) => {
                let mut s = self.stringify(a, span)?;
                let t = self.stringify(b, span)?;
                s.push_str(&t);
                self.alloc_str(s, span)
            }
            _ => Ok(Value::Num(
                to_number(&self.heap, a) + to_number(&self.heap, b),
            )),
        }
    }

    fn vector_op(
        &mut self,
        op: BinaryOp,
        a: Value<'s>,
        b: Value<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        use BinaryOp as B;
        match (op, a, b) {
            (B::Sub, Value::Array(x), Value::Array(y)) => {
                let (x, y) = (self.numbers(x, span)?, self.numbers(y, span)?);
                let diff = zip_padded(&x, &y, |p, q| p - q);
                self.alloc_nums(&diff, span)
            }
            (B::Mul, Value::Array(_), Value::Array(_)) => Err(type_error(
                "cannot multiply two arrays; use dot() for a dot product or mul() to scale",
                span,
            )),
            (B::Mul, Value::Array(x), k) | (B::Mul, k, Value::Array(x)) => {
                let k = to_number(&self.heap, k);
                let x = self.numbers(x, span)?;
                let scaled: Vec<f64> = x.iter().map(|v| v * k).collect();
                self.alloc_nums(&scaled, span)
            }
            (B::Div, Value::Array(x), k) if !matches!(k, Value::Array(_)) => {
                let k = to_number(&self.heap, k);
                let x = self.numbers(x, span)?;
                let scaled: Vec<f64> = x.iter().map(|v| v / k).collect();
                self.alloc_nums(&scaled, span)
            }
            (_, Value::Array(_), _) | (_, _, Value::Array(_)) => Err(type_error(
                match op {
                    B::Sub => {
                        "cannot subtract an array and a number; subtract arrays of the same kind"
                    }
                    _ => "cannot divide by an array",
                },
                span,
            )),
            _ => {
                let (x, y) = (to_number(&self.heap, a), to_number(&self.heap, b));
                Ok(number_op(op, x, y).unwrap_or(Value::Num(f64::NAN)))
            }
        }
    }

    fn compare(
        &mut self,
        op: BinaryOp,
        a: Value<'s>,
        b: Value<'s>,
        span: Span,
    ) -> R<'s, Value<'s>> {
        let a = if matches!(a, Value::Array(_) | Value::Object(_)) {
            let s = self.stringify(a, span)?;
            self.alloc_str(s, span)?
        } else {
            a
        };
        let b = if matches!(b, Value::Array(_) | Value::Object(_)) {
            let s = self.stringify(b, span)?;
            self.alloc_str(s, span)?
        } else {
            b
        };
        if let (Value::Str(x), Value::Str(y)) = (a, b) {
            let ord = compare_strings(self.heap.text(x), self.heap.text(y));
            use std::cmp::Ordering::*;
            return Ok(Value::Bool(match op {
                BinaryOp::Lt => ord == Less,
                BinaryOp::Le => ord != Greater,
                BinaryOp::Gt => ord == Greater,
                _ => ord != Less,
            }));
        }
        let (x, y) = (to_number(&self.heap, a), to_number(&self.heap, b));
        Ok(number_op(op, x, y).unwrap_or(Value::Bool(false)))
    }

    // ---- result ----

    fn result(&mut self, v: Value<'s>, span: Span) -> R<'s, PropertyValue> {
        let v = self.prim(v, span)?;
        let id = self.input.property;
        let kind = match id {
            PropertyId::Effect { .. } => self.input.value.kind(),
            _ => id.kind(),
        };
        let ae = match kind {
            PropertyKind::Scalar => PropertyValue::Scalar(match v {
                Value::Num(x) => x,
                Value::Bool(b) => f64::from(u8::from(b)),
                Value::Array(h) => {
                    let message = match self.heap.array(h).len() {
                        1 => "the result must be a number, not an array".to_owned(),
                        len => format!("the result must have 1 dimension, not {len}"),
                    };
                    return Err(type_error(message, span));
                }
                other => {
                    return Err(type_error(
                        format!("the result must be a number, not {}", other.type_of()),
                        span,
                    ));
                }
            }),
            PropertyKind::Vec2 => {
                let n = self.result_numbers(v, 2, span)?;
                PropertyValue::Vec2([
                    n.first().copied().unwrap_or(0.0),
                    n.get(1).copied().unwrap_or(0.0),
                ])
            }
            PropertyKind::Vec3 => {
                let n = self.result_numbers(v, 3, span)?;
                let c = |i: usize| n.get(i).copied().unwrap_or(0.0);
                PropertyValue::Vec3([c(0), c(1), c(2)])
            }
            PropertyKind::ColorRgba => {
                let mut n = self.result_numbers(v, 3, span)?;
                if n.len() < 4 {
                    n.push(1.0);
                }
                let c = |i: usize| n.get(i).copied().unwrap_or(1.0) as f32;
                let rgba = [c(0), c(1), c(2), c(3)];
                if rgba.iter().any(|x| !x.is_finite()) {
                    return Err(range_error("the result is not a finite number", span));
                }
                PropertyValue::ColorRgba(rgba)
            }
            PropertyKind::Bool => PropertyValue::Bool(match v {
                Value::Bool(b) => b,
                Value::Num(x) => x != 0.0 && !x.is_nan(),
                other => {
                    return Err(type_error(
                        format!(
                            "the result must be a boolean or a number, not {}",
                            other.type_of()
                        ),
                        span,
                    ));
                }
            }),
            PropertyKind::Text => PropertyValue::Text(self.stringify(v, span)?),
            PropertyKind::Enum => match v {
                Value::Str(s) => PropertyValue::Enum(self.heap.text(s).to_owned()),
                // A Layer Control holds the item id of a layer of its composition.
                Value::Layer(h) => PropertyValue::Enum(
                    self.heap
                        .layers
                        .get(h as usize)
                        .map(|l| l.item.to_string())
                        .unwrap_or_default(),
                ),
                Value::Null => PropertyValue::Enum(String::new()),
                other => {
                    return Err(type_error(
                        format!("the result must be a string, not {}", other.type_of()),
                        span,
                    ));
                }
            },
            PropertyKind::Path => {
                return Err(type_error("path expressions are not supported", span));
            }
        };
        let finite = match &ae {
            PropertyValue::Scalar(x) => x.is_finite(),
            PropertyValue::Vec2(v) => v.iter().all(|x| x.is_finite()),
            PropertyValue::Vec3(v) => v.iter().all(|x| x.is_finite()),
            _ => true,
        };
        if !finite {
            return Err(range_error("the result is not a finite number", span));
        }
        let (width, height) = if units::needs_comp_size(id) {
            self.comp_size(None, span)?
        } else {
            (0.0, 0.0)
        };
        Ok(units::to_native(id, ae, width, height))
    }

    /// At least `n` numbers from an array result (extra components ignored).
    fn result_numbers(&mut self, v: Value<'s>, n: usize, span: Span) -> R<'s, Vec<f64>> {
        match v {
            Value::Array(h) => {
                let len = self.heap.array(h).len();
                if len < n {
                    return Err(type_error(
                        format!("the result must have {n} dimensions, not {len}"),
                        span,
                    ));
                }
                let mut nums = self.numbers(h, span)?;
                nums.truncate(n.max(4).min(len));
                Ok(nums)
            }
            Value::Num(_) | Value::Bool(_) => Err(type_error(
                format!("the result must have {n} dimensions, not 1"),
                span,
            )),
            other => Err(type_error(
                format!(
                    "the result must be an array of {n} numbers, not {}",
                    other.type_of()
                ),
                span,
            )),
        }
    }
}

/// An exact non-negative integer below [`MAX_ARRAY`] as an index.
pub(super) fn array_index(i: f64) -> Option<usize> {
    (i >= 0.0 && i.fract() == 0.0 && i < MAX_ARRAY as f64).then_some(i as usize)
}

/// Component-wise `f` over two vectors, the shorter padded with zeros.
pub(super) fn zip_padded(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    (0..a.len().max(b.len()))
        .map(|i| {
            f(
                a.get(i).copied().unwrap_or(0.0),
                b.get(i).copied().unwrap_or(0.0),
            )
        })
        .collect()
}

/// A binary operator on two numbers, `None` for `+` with concatenation semantics never needed
/// here and for the equality operators handled by the caller.
fn number_op<'s>(op: BinaryOp, x: f64, y: f64) -> Option<Value<'s>> {
    use BinaryOp as B;
    Some(match op {
        B::Add => Value::Num(x + y),
        B::Sub => Value::Num(x - y),
        B::Mul => Value::Num(x * y),
        B::Div => Value::Num(x / y),
        B::Rem => Value::Num(x % y),
        B::Pow => Value::Num(js_pow(x, y)),
        B::Lt => Value::Bool(x < y),
        B::Le => Value::Bool(x <= y),
        B::Gt => Value::Bool(x > y),
        B::Ge => Value::Bool(x >= y),
        B::Eq | B::StrictEq => Value::Bool(x == y),
        B::Ne | B::StrictNe => Value::Bool(x != y),
        B::BitAnd => Value::Num(f64::from(to_int32(x) & to_int32(y))),
        B::BitOr => Value::Num(f64::from(to_int32(x) | to_int32(y))),
        B::BitXor => Value::Num(f64::from(to_int32(x) ^ to_int32(y))),
        B::Shl => Value::Num(f64::from(to_int32(x).wrapping_shl(to_uint32(y) & 31))),
        B::Shr => Value::Num(f64::from(to_int32(x).wrapping_shr(to_uint32(y) & 31))),
        B::UShr => Value::Num(f64::from(to_uint32(x).wrapping_shr(to_uint32(y) & 31))),
    })
}

/// JavaScript's ToBoolean (property objects already read).
pub(super) fn truthy(heap: &Heap<'_>, v: Value<'_>) -> bool {
    match v {
        Value::Uninit | Value::Undefined | Value::Null => false,
        Value::Bool(b) => b,
        Value::Num(x) => x != 0.0 && !x.is_nan(),
        Value::Str(s) => !heap.text(s).is_empty(),
        _ => true,
    }
}

/// JavaScript's ToNumber (property objects already read). An array is its single element's
/// number (`[5]` is 5, `[]` is 0, longer arrays NaN), as JavaScript's string round trip gives.
pub(super) fn to_number(heap: &Heap<'_>, v: Value<'_>) -> f64 {
    to_number_depth(heap, v, 0)
}

fn to_number_depth(heap: &Heap<'_>, v: Value<'_>, depth: u32) -> f64 {
    match v {
        Value::Uninit | Value::Undefined => f64::NAN,
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(b)),
        Value::Num(x) => x,
        Value::Str(s) => string_to_number(heap.text(s)),
        Value::Array(h) => match heap.array(h) {
            [] => 0.0,
            [only] if depth < 64 => match only {
                Value::Undefined | Value::Null => 0.0,
                other => to_number_depth(heap, *other, depth + 1),
            },
            // Past 64 levels (or in a cycle) an array prints as empty, so it reads as 0.
            [_] => 0.0,
            _ => f64::NAN,
        },
        _ => f64::NAN,
    }
}

pub(super) fn namespace_member<'s>(ns: Ns, atom: Option<Atom>) -> Value<'s> {
    use std::f64::consts as c;
    let Some(atom) = atom else {
        return Value::Undefined;
    };
    let f = |m: MathFn| Value::Builtin(Builtin::Math(m));
    match (ns, atom) {
        (Ns::Math, Atom::Pi) => Value::Num(c::PI),
        (Ns::Math, Atom::E) => Value::Num(c::E),
        (Ns::Math, Atom::Ln2) => Value::Num(c::LN_2),
        (Ns::Math, Atom::Ln10) => Value::Num(c::LN_10),
        (Ns::Math, Atom::Log2e) => Value::Num(c::LOG2_E),
        (Ns::Math, Atom::Log10e) => Value::Num(c::LOG10_E),
        (Ns::Math, Atom::Sqrt2) => Value::Num(c::SQRT_2),
        (Ns::Math, Atom::Sqrt1_2) => Value::Num(c::FRAC_1_SQRT_2),
        (Ns::Math, Atom::Random) => Value::Builtin(Builtin::Random),
        (Ns::Math, Atom::Abs) => f(MathFn::Abs),
        (Ns::Math, Atom::Acos) => f(MathFn::Acos),
        (Ns::Math, Atom::Asin) => f(MathFn::Asin),
        (Ns::Math, Atom::Atan) => f(MathFn::Atan),
        (Ns::Math, Atom::Atan2) => f(MathFn::Atan2),
        (Ns::Math, Atom::Ceil) => f(MathFn::Ceil),
        (Ns::Math, Atom::Cos) => f(MathFn::Cos),
        (Ns::Math, Atom::Exp) => f(MathFn::Exp),
        (Ns::Math, Atom::Floor) => f(MathFn::Floor),
        (Ns::Math, Atom::Log) => f(MathFn::Log),
        (Ns::Math, Atom::Log10) => f(MathFn::Log10),
        (Ns::Math, Atom::Log2) => f(MathFn::Log2),
        (Ns::Math, Atom::Max) => f(MathFn::Max),
        (Ns::Math, Atom::Min) => f(MathFn::Min),
        (Ns::Math, Atom::Pow) => f(MathFn::Pow),
        (Ns::Math, Atom::Round) => f(MathFn::Round),
        (Ns::Math, Atom::Sign) => f(MathFn::Sign),
        (Ns::Math, Atom::Sin) => f(MathFn::Sin),
        (Ns::Math, Atom::Sqrt) => f(MathFn::Sqrt),
        (Ns::Math, Atom::Tan) => f(MathFn::Tan),
        (Ns::Math, Atom::Trunc) => f(MathFn::Trunc),
        (Ns::Math, Atom::Hypot) => f(MathFn::Hypot),
        (Ns::Math, Atom::Cbrt) => f(MathFn::Cbrt),
        (Ns::Array, Atom::IsArray) => Value::Builtin(Builtin::IsArray),
        (Ns::Object, Atom::Keys) => Value::Builtin(Builtin::Keys),
        _ => Value::Undefined,
    }
}
