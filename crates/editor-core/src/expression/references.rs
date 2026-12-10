//! What a program can read beyond its own layer, from the syntax tree alone.
//!
//! The rules are local to each place a layer can come from, so they hold however values flow
//! through variables and functions afterwards:
//! - `layer("x")`, `thisComp.layer("x")` and `prop("x", ...)` name `(None, "x")`;
//!   `comp("c").layer("x")` names `(Some("c"), "x")`. Any other argument (a number, a computed
//!   value) or any other receiver of `.layer(...)` is dynamic.
//! - `.parent` and the `toComp` family (which follow the parent chain) are dynamic.
//! - A Layer Control is the one property whose value is a layer. Its parameter is named
//!   `"Layer"` ([`ExpressionControlKind::param_name`]) and its registry key contains
//!   `control:layer:`, so an effect parameter read is dynamic unless its key is a string literal
//!   other than `"Layer"`, a property key (`.property(k)`, `prop(_, k)`, calling a layer or an
//!   unknown value) is dynamic unless it is a literal without `control:layer:`, and an effect
//!   object used any other way than read on the spot (stored, passed) is dynamic.
//!
//! [`ExpressionControlKind::param_name`]: editor_types::property::ExpressionControlKind::param_name

use super::References;
use super::ast::*;
use super::resolve::FnOnly;

pub(super) fn extract(script: &Script, fn_only: &FnOnly) -> References {
    let mut walker = Walker {
        fn_only,
        refs: References::default(),
    };
    walker.stmts(&script.body);
    walker.scope(&script.scope);
    walker.refs
}

struct Walker<'a> {
    fn_only: &'a FnOnly,
    refs: References,
}

fn literal(node: Option<&Node>) -> Option<&str> {
    match node.map(|n| &n.kind) {
        Some(Expr::Str(s)) => Some(s),
        _ => None,
    }
}

fn is_global(node: &Node, g: Global) -> bool {
    matches!(&node.kind, Expr::Ident(Ident { res: Res::Global(x), .. }) if *x == g)
}

/// `effect(...)` or `<anything>.effect(...)`: its receiver (if any) and arguments.
fn effect_call(node: &Node) -> Option<(Option<&Node>, &[Node])> {
    let Expr::Call { callee, args } = &node.kind else {
        return None;
    };
    match &callee.kind {
        Expr::Member {
            object,
            atom: Some(Atom::Effect),
            ..
        } => Some((Some(object), args)),
        Expr::Ident(Ident {
            res: Res::Global(Global::LayerMember(Atom::Effect)),
            ..
        }) => Some((None, args)),
        _ => None,
    }
}

impl Walker<'_> {
    fn dynamic(&mut self) {
        self.refs.dynamic = true;
    }

    fn item(&mut self, comp: Option<&str>, arg: Option<&Node>) {
        match literal(arg) {
            Some(name) => {
                let entry = (comp.map(str::to_owned), name.to_owned());
                if !self.refs.items.contains(&entry) {
                    self.refs.items.push(entry);
                }
            }
            None => self.dynamic(),
        }
    }

    /// A property registry key that might name a Layer Control.
    fn property_key(&mut self, arg: Option<&Node>) {
        match arg.map(|n| &n.kind) {
            None | Some(Expr::Num(_)) => {}
            Some(Expr::Str(s)) if !s.contains("control:layer:") => {}
            _ => self.dynamic(),
        }
    }

    /// An effect parameter key: only a literal name other than `"Layer"` is static.
    fn param_key(&mut self, arg: Option<&Node>) {
        match literal(arg) {
            Some(name) if name != "Layer" => {}
            _ => self.dynamic(),
        }
    }

    fn scope(&mut self, scope: &Scope) {
        for f in &scope.functions {
            self.function(&f.def);
        }
    }

    fn function(&mut self, def: &FunctionDef) {
        match &def.body {
            FnBody::Block(stmts) => self.stmts(stmts),
            FnBody::Expr(e) => self.expr(e),
        }
        self.scope(&def.scope);
    }

    fn stmts(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    fn block(&mut self, block: &Block) {
        self.stmts(&block.body);
        self.scope(&block.scope);
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Expr(e) => self.expr(e),
            Stmt::Throw(e, _) => self.expr(e),
            Stmt::Decl(_, items) => {
                for item in items {
                    if let Some(init) = &item.init {
                        self.expr(init);
                    }
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (test, body) in branches {
                    self.expr(test);
                    self.stmt(body);
                }
                if let Some(s) = otherwise {
                    self.stmt(s);
                }
            }
            Stmt::For {
                init,
                test,
                update,
                body,
                ..
            } => {
                if let Some(i) = init {
                    self.stmt(i);
                }
                if let Some(t) = test {
                    self.expr(t);
                }
                if let Some(u) = update {
                    self.expr(u);
                }
                self.stmt(body);
            }
            Stmt::ForOf {
                target,
                iterable,
                body,
                ..
            } => {
                if let ForTarget::Place(p) = &**target {
                    self.expr(p);
                }
                self.expr(iterable);
                self.stmt(body);
            }
            Stmt::While { test, body, .. } | Stmt::DoWhile { body, test, .. } => {
                self.expr(test);
                self.stmt(body);
            }
            Stmt::Return(value, _) => {
                if let Some(v) = value {
                    self.expr(v);
                }
            }
            Stmt::Switch {
                scope,
                discriminant,
                cases,
            } => {
                self.expr(discriminant);
                for case in cases {
                    if let Some(t) = &case.test {
                        self.expr(t);
                    }
                    self.stmts(&case.body);
                }
                self.scope(scope);
            }
            Stmt::Try {
                block,
                catch,
                finally,
            } => {
                self.block(block);
                if let Some(c) = catch {
                    self.block(&c.block);
                }
                if let Some(f) = finally {
                    self.block(f);
                }
            }
            Stmt::Block(b) => self.block(b),
            Stmt::Break | Stmt::Continue | Stmt::Empty => {}
        }
    }

    /// The parts of an effect call read on the spot (not an escape of the effect object).
    fn effect_parts(&mut self, receiver: Option<&Node>, args: &[Node]) {
        if let Some(r) = receiver {
            self.expr(r);
        }
        self.exprs(args);
    }

    fn exprs(&mut self, nodes: &[Node]) {
        for n in nodes {
            self.expr(n);
        }
    }

    fn expr(&mut self, node: &Node) {
        if let Some((receiver, args)) = effect_call(node) {
            // Reached here, the effect object escapes (stored, passed, returned).
            self.dynamic();
            self.effect_parts(receiver, args);
            return;
        }
        match &node.kind {
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
            Expr::Ident(id) => {
                if let Res::Global(Global::LayerMember(
                    Atom::Parent | Atom::ToComp | Atom::FromComp | Atom::ToWorld | Atom::FromWorld,
                )) = id.res
                {
                    self.dynamic();
                }
            }
            Expr::Array(items) => {
                for item in items.iter().flatten() {
                    self.expr(item);
                }
            }
            Expr::Object(props) => {
                for (_, v) in props {
                    self.expr(v);
                }
            }
            Expr::Function(def) => self.function(def),
            Expr::Unary(_, a) | Expr::Update { target: a, .. } => self.expr(a),
            Expr::Binary(first, rest) => {
                self.expr(first);
                for (_, n) in rest {
                    self.expr(n);
                }
            }
            Expr::Logical(first, rest) => {
                self.expr(first);
                for (_, n) in rest {
                    self.expr(n);
                }
            }
            Expr::Conditional(a, b, c) => {
                self.expr(a);
                self.expr(b);
                self.expr(c);
            }
            Expr::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            Expr::Member { object, atom, .. } => self.member(object, *atom),
            Expr::Index { object, index } => {
                self.expr(object);
                self.expr(index);
            }
            Expr::Call { callee, args } => self.call(callee, args),
            Expr::Sequence(items) => self.exprs(items),
        }
    }

    fn member(&mut self, object: &Node, atom: Option<Atom>) {
        if matches!(
            atom,
            Some(Atom::Parent | Atom::ToComp | Atom::FromComp | Atom::ToWorld | Atom::FromWorld)
        ) {
            self.dynamic();
        }
        if let Some((receiver, args)) = effect_call(object) {
            if !matches!(atom, Some(Atom::Name | Atom::NumProperties)) {
                self.dynamic();
            }
            self.effect_parts(receiver, args);
            return;
        }
        self.expr(object);
    }

    fn call(&mut self, callee: &Node, args: &[Node]) {
        let first = args.first();
        // Calling an effect: a parameter read.
        if let Some((receiver, eargs)) = effect_call(callee) {
            self.param_key(first);
            self.effect_parts(receiver, eargs);
            self.exprs(args);
            return;
        }
        match &callee.kind {
            Expr::Ident(Ident {
                res: Res::Global(Global::Fn(f)),
                ..
            }) => match f {
                Builtin::Layer => self.item(None, first),
                Builtin::Prop => {
                    self.item(None, first);
                    self.property_key(args.get(1));
                }
                Builtin::Comp if literal(first).is_none() => self.dynamic(),
                _ => {}
            },
            // `thisLayer("key")`: a property of the layer by registry key.
            Expr::Ident(Ident {
                res: Res::Global(Global::ThisLayer),
                ..
            }) => self.property_key(first),
            Expr::Ident(Ident {
                res: Res::Global(_) | Res::Pending,
                ..
            }) => {}
            Expr::Ident(Ident {
                res: Res::Local { binding, .. },
                ..
            }) => {
                if !self
                    .fn_only
                    .get(*binding as usize)
                    .copied()
                    .unwrap_or(false)
                {
                    self.property_key(first);
                }
            }
            Expr::Member {
                object,
                atom: Some(Atom::Layer),
                ..
            } => {
                if is_global(object, Global::ThisComp) {
                    self.item(None, first);
                } else if let Expr::Call {
                    callee: comp_callee,
                    args: comp_args,
                } = &object.kind
                    && is_global(comp_callee, Global::Fn(Builtin::Comp))
                    && let Some(comp) = literal(comp_args.first())
                {
                    self.item(Some(comp), first);
                } else {
                    self.dynamic();
                }
            }
            Expr::Member {
                object,
                atom: Some(Atom::Param),
                ..
            } => {
                if let Some((receiver, eargs)) = effect_call(object) {
                    self.param_key(first);
                    self.effect_parts(receiver, eargs);
                    self.exprs(args);
                    return;
                }
                self.param_key(first);
            }
            // `.property(k)`, or a method of a user object that may hold a layer.
            Expr::Member {
                atom: Some(Atom::Property) | None,
                ..
            } => self.property_key(first),
            Expr::Member { .. } | Expr::Function(_) => {}
            // Calling a computed value (`thisComp.layer("a")("key")`, `f()(k)`): maybe a layer.
            _ => self.property_key(first),
        }
        self.expr(callee);
        self.exprs(args);
    }
}
