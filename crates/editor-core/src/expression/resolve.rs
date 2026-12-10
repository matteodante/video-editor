//! Name resolution: every identifier becomes a frame slot (`depth` function frames up) or a
//! runtime global, so evaluation never looks a name up.
//!
//! `var` and function declarations are hoisted to their function, `let` and `const` live in
//! their block (with a "not initialized" state until the declaration runs), and a name assigned
//! without any declaration (`amp = 50`, common in After Effects expressions) becomes a top-level
//! variable that reads as "not defined" until assigned. Builtin names are only a fallback: a
//! declaration named `time` or `linear` shadows the builtin.

use std::collections::BTreeMap;

use super::Diagnostic;
use super::ast::*;

/// For each binding, whether every value ever stored in it is a function (so calling it is a
/// plain function call, never a layer's or effect's call syntax). Used by reference extraction.
pub(super) type FnOnly = Vec<bool>;

struct Info {
    mode: Mode,
    func: usize,
    slot: u32,
    fn_only: bool,
}

struct Level {
    names: BTreeMap<String, u32>,
}

struct Resolver<'a> {
    line_starts: &'a [u32],
    /// Next free slot of each function being resolved (index 0 is the script).
    funcs: Vec<u32>,
    /// The scope level holding each open function's parameters and `var`s.
    func_tops: Vec<usize>,
    levels: Vec<Level>,
    bindings: Vec<Info>,
    implicit: Vec<u32>,
}

pub(super) fn line_column(line_starts: &[u32], offset: u32) -> (u32, u32) {
    let line = line_starts.partition_point(|&s| s <= offset).max(1);
    let start = line_starts.get(line - 1).copied().unwrap_or(0);
    (line as u32, offset.saturating_sub(start) + 1)
}

pub(super) fn resolve(script: &mut Script) -> Result<FnOnly, Diagnostic> {
    let line_starts = std::mem::take(&mut script.line_starts);
    let mut r = Resolver {
        line_starts: &line_starts,
        funcs: vec![0],
        func_tops: vec![0],
        levels: vec![Level {
            names: BTreeMap::new(),
        }],
        bindings: Vec::new(),
        implicit: Vec::new(),
    };
    let result = r.script(script);
    let implicit = std::mem::take(&mut r.implicit);
    let slots = r.funcs.first().copied().unwrap_or(0);
    let fn_only = r.bindings.iter().map(|b| b.fn_only).collect();
    script.line_starts = line_starts;
    result?;
    script.scope.lexical.extend(implicit);
    script.num_slots = slots;
    Ok(fn_only)
}

impl Resolver<'_> {
    fn error(&self, span: Span, message: String) -> Diagnostic {
        let (line, column) = line_column(self.line_starts, span.start);
        Diagnostic {
            message: format!("SyntaxError: {message}"),
            line,
            column,
            start: span.start,
            end: span.end,
        }
    }

    fn func_index(&self) -> usize {
        self.funcs.len().saturating_sub(1)
    }

    fn alloc_slot(&mut self, func: usize) -> u32 {
        match self.funcs.get_mut(func) {
            Some(next) => {
                let slot = *next;
                *next += 1;
                slot
            }
            None => 0,
        }
    }

    /// Declares `name` in scope level `level`; a second `var` of a name reuses its binding.
    fn declare(
        &mut self,
        level: usize,
        name: &str,
        mode: Mode,
        span: Span,
    ) -> Result<u32, Diagnostic> {
        if let Some(&id) = self.levels.get(level).and_then(|l| l.names.get(name)) {
            let existing = self.bindings.get(id as usize).map(|b| b.mode);
            if mode == Mode::Var && existing == Some(Mode::Var) {
                return Ok(id);
            }
            return Err(self.error(
                span,
                format!("Identifier '{name}' has already been declared"),
            ));
        }
        let func = self.func_index();
        let slot = self.alloc_slot(func);
        let id = self.bindings.len() as u32;
        self.bindings.push(Info {
            mode,
            func,
            slot,
            fn_only: true,
        });
        if let Some(l) = self.levels.get_mut(level) {
            l.names.insert(name.to_owned(), id);
        }
        Ok(id)
    }

    fn slot_of(&self, id: u32) -> u32 {
        self.bindings.get(id as usize).map_or(0, |b| b.slot)
    }

    fn not_fn(&mut self, id: u32) {
        if let Some(b) = self.bindings.get_mut(id as usize) {
            b.fn_only = false;
        }
    }

    fn current_level(&self) -> usize {
        self.levels.len().saturating_sub(1)
    }

    fn func_top(&self) -> usize {
        self.func_tops.last().copied().unwrap_or(0)
    }

    fn lookup(&mut self, name: &str) -> Res {
        for level in self.levels.iter().rev() {
            if let Some(&id) = level.names.get(name)
                && let Some(info) = self.bindings.get(id as usize)
            {
                return Res::Local {
                    depth: (self.func_index() - info.func) as u16,
                    slot: info.slot,
                    mode: info.mode,
                    binding: id,
                };
            }
        }
        if let Some(g) = global(name) {
            return Res::Global(g);
        }
        let slot = self.alloc_slot(0);
        let id = self.bindings.len() as u32;
        self.bindings.push(Info {
            mode: Mode::Implicit,
            func: 0,
            slot,
            fn_only: true,
        });
        if let Some(top) = self.levels.first_mut() {
            top.names.insert(name.to_owned(), id);
        }
        self.implicit.push(slot);
        Res::Local {
            depth: self.func_index() as u16,
            slot,
            mode: Mode::Implicit,
            binding: id,
        }
    }

    fn push_level(&mut self) {
        self.levels.push(Level {
            names: BTreeMap::new(),
        });
    }

    fn pop_level(&mut self) {
        self.levels.pop();
    }

    fn script(&mut self, script: &mut Script) -> Result<(), Diagnostic> {
        self.hoist_vars(&mut script.body)?;
        self.declare_lexical(&mut script.scope, &mut script.body)?;
        self.statements(&mut script.body)?;
        self.function_decls(&mut script.scope)
    }

    // ---- declarations ----

    /// Hoists every `var` of a function body (not of nested functions) to the function's level.
    fn hoist_vars(&mut self, stmts: &mut [Stmt]) -> Result<(), Diagnostic> {
        for stmt in stmts {
            self.hoist_stmt(stmt)?;
        }
        Ok(())
    }

    fn hoist_stmt(&mut self, stmt: &mut Stmt) -> Result<(), Diagnostic> {
        let top = self.func_top();
        match stmt {
            Stmt::Decl(DeclKind::Var, items) => {
                for item in items {
                    let id = self.declare(top, &item.target.name, Mode::Var, item.target.span)?;
                    item.target.slot = self.slot_of(id);
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (_, body) in branches {
                    self.hoist_stmt(body)?;
                }
                if let Some(s) = otherwise {
                    self.hoist_stmt(s)?;
                }
            }
            Stmt::For { init, body, .. } => {
                if let Some(init) = init {
                    self.hoist_stmt(init)?;
                }
                self.hoist_stmt(body)?;
            }
            Stmt::ForOf { target, body, .. } => {
                if let ForTarget::Decl(DeclKind::Var, b) = &mut **target {
                    let id = self.declare(top, &b.name, Mode::Var, b.span)?;
                    b.slot = self.slot_of(id);
                }
                self.hoist_stmt(body)?;
            }
            Stmt::While { body, .. } | Stmt::DoWhile { body, .. } => self.hoist_stmt(body)?,
            Stmt::Switch { cases, .. } => {
                for case in cases {
                    self.hoist_vars(&mut case.body)?;
                }
            }
            Stmt::Try {
                block,
                catch,
                finally,
            } => {
                self.hoist_vars(&mut block.body)?;
                if let Some(c) = catch {
                    self.hoist_vars(&mut c.block.body)?;
                }
                if let Some(f) = finally {
                    self.hoist_vars(&mut f.body)?;
                }
            }
            Stmt::Block(block) => self.hoist_vars(&mut block.body)?,
            _ => {}
        }
        Ok(())
    }

    /// Declares the `let`/`const` and function declarations of one block level.
    fn declare_lexical(&mut self, scope: &mut Scope, stmts: &mut [Stmt]) -> Result<(), Diagnostic> {
        let level = self.current_level();
        for stmt in stmts {
            if let Stmt::Decl(kind @ (DeclKind::Let | DeclKind::Const), items) = stmt {
                let mode = if *kind == DeclKind::Let {
                    Mode::Let
                } else {
                    Mode::Const
                };
                for item in items {
                    let id = self.declare(level, &item.target.name, mode, item.target.span)?;
                    item.target.slot = self.slot_of(id);
                    scope.lexical.push(item.target.slot);
                }
            }
        }
        for f in &mut scope.functions {
            let id = self.declare(level, &f.name, Mode::Var, f.span)?;
            f.slot = self.slot_of(id);
        }
        Ok(())
    }

    fn function_decls(&mut self, scope: &mut Scope) -> Result<(), Diagnostic> {
        for f in &mut scope.functions {
            self.function(&mut f.def)?;
        }
        Ok(())
    }

    // ---- statements ----

    fn statements(&mut self, stmts: &mut [Stmt]) -> Result<(), Diagnostic> {
        for stmt in stmts {
            self.statement(stmt)?;
        }
        Ok(())
    }

    fn block(&mut self, block: &mut Block) -> Result<(), Diagnostic> {
        self.push_level();
        self.declare_lexical(&mut block.scope, &mut block.body)?;
        self.statements(&mut block.body)?;
        self.function_decls(&mut block.scope)?;
        self.pop_level();
        Ok(())
    }

    fn statement(&mut self, stmt: &mut Stmt) -> Result<(), Diagnostic> {
        match stmt {
            Stmt::Expr(e) => self.expr(e)?,
            Stmt::Decl(kind, items) => {
                for item in items {
                    if let Some(init) = &mut item.init {
                        self.expr(init)?;
                    }
                    let id = match kind {
                        DeclKind::Var => self
                            .levels
                            .get(self.func_top())
                            .and_then(|l| l.names.get(&item.target.name))
                            .copied(),
                        DeclKind::Let | DeclKind::Const => self
                            .levels
                            .last()
                            .and_then(|l| l.names.get(&item.target.name))
                            .copied(),
                    };
                    let Some(id) = id else {
                        return Err(self.error(
                            item.target.span,
                            "Lexical declaration cannot appear in a single-statement context"
                                .to_owned(),
                        ));
                    };
                    item.target.slot = self.slot_of(id);
                    if let Some(init) = &item.init
                        && !matches!(init.kind, Expr::Function(_))
                    {
                        self.not_fn(id);
                    }
                }
            }
            Stmt::If {
                branches,
                otherwise,
            } => {
                for (test, body) in branches {
                    self.expr(test)?;
                    self.statement(body)?;
                }
                if let Some(s) = otherwise {
                    self.statement(s)?;
                }
            }
            Stmt::For {
                scope,
                init,
                test,
                update,
                body,
                ..
            } => {
                self.push_level();
                if let Some(init) = init {
                    if let Stmt::Decl(DeclKind::Let | DeclKind::Const, _) = &mut **init {
                        self.declare_lexical(scope, std::slice::from_mut(&mut **init))?;
                    }
                    self.statement(init)?;
                }
                if let Some(t) = test {
                    self.expr(t)?;
                }
                if let Some(u) = update {
                    self.expr(u)?;
                }
                self.statement(body)?;
                self.pop_level();
            }
            Stmt::ForOf {
                scope,
                target,
                iterable,
                body,
                ..
            } => {
                self.push_level();
                match &mut **target {
                    ForTarget::Decl(kind, b) => {
                        let id = match kind {
                            DeclKind::Var => self
                                .levels
                                .get(self.func_top())
                                .and_then(|l| l.names.get(&b.name))
                                .copied()
                                .unwrap_or(0),
                            DeclKind::Let | DeclKind::Const => {
                                let mode = if *kind == DeclKind::Let {
                                    Mode::Let
                                } else {
                                    Mode::Const
                                };
                                let level = self.current_level();
                                let id = self.declare(level, &b.name, mode, b.span)?;
                                scope.lexical.push(self.slot_of(id));
                                id
                            }
                        };
                        b.slot = self.slot_of(id);
                        self.not_fn(id);
                    }
                    ForTarget::Place(place) => {
                        self.expr(place)?;
                        self.write(place, false);
                    }
                }
                self.expr(iterable)?;
                self.statement(body)?;
                self.pop_level();
            }
            Stmt::While { test, body, .. } | Stmt::DoWhile { body, test, .. } => {
                self.expr(test)?;
                self.statement(body)?;
            }
            Stmt::Return(value, _) => {
                if let Some(v) = value {
                    self.expr(v)?;
                }
            }
            Stmt::Throw(value, _) => self.expr(value)?,
            Stmt::Switch {
                scope,
                discriminant,
                cases,
            } => {
                self.expr(discriminant)?;
                self.push_level();
                for case in cases.iter_mut() {
                    self.declare_lexical_only(scope, &mut case.body)?;
                }
                self.declare_lexical(scope, &mut [])?;
                for case in cases {
                    if let Some(t) = &mut case.test {
                        self.expr(t)?;
                    }
                    self.statements(&mut case.body)?;
                }
                self.function_decls(scope)?;
                self.pop_level();
            }
            Stmt::Try {
                block,
                catch,
                finally,
            } => {
                self.block(block)?;
                if let Some(c) = catch {
                    self.push_level();
                    if let Some(p) = &mut c.param {
                        let level = self.current_level();
                        let id = self.declare(level, &p.name, Mode::Var, p.span)?;
                        p.slot = self.slot_of(id);
                        self.not_fn(id);
                    }
                    self.block(&mut c.block)?;
                    self.pop_level();
                }
                if let Some(f) = finally {
                    self.block(f)?;
                }
            }
            Stmt::Block(block) => self.block(block)?,
            Stmt::Break | Stmt::Continue | Stmt::Empty => {}
        }
        Ok(())
    }

    /// `let`/`const` of one statement list into an existing level (a switch's cases share one).
    fn declare_lexical_only(
        &mut self,
        scope: &mut Scope,
        stmts: &mut [Stmt],
    ) -> Result<(), Diagnostic> {
        let functions = std::mem::take(&mut scope.functions);
        let result = self.declare_lexical(scope, stmts);
        scope.functions = functions;
        result
    }

    // ---- functions and expressions ----

    fn function(&mut self, def: &mut FunctionDef) -> Result<(), Diagnostic> {
        self.funcs.push(0);
        let mut levels = 0;
        if let (Some(name), Some(_)) = (&def.name, def.self_slot) {
            self.push_level();
            levels += 1;
            let level = self.current_level();
            let id = self.declare(level, name, Mode::Var, def.span)?;
            def.self_slot = Some(self.slot_of(id));
        }
        self.push_level();
        levels += 1;
        self.func_tops.push(self.current_level());
        let top = self.current_level();
        for p in &mut def.params {
            let id = self.declare(top, &p.name, Mode::Var, p.span)?;
            p.slot = self.slot_of(id);
            self.not_fn(id);
        }
        match &mut def.body {
            FnBody::Block(stmts) => {
                self.hoist_vars(stmts)?;
                self.declare_lexical(&mut def.scope, stmts)?;
                self.statements(stmts)?;
            }
            FnBody::Expr(e) => self.expr(e)?,
        }
        self.function_decls(&mut def.scope)?;
        for _ in 0..levels {
            self.pop_level();
        }
        self.func_tops.pop();
        def.num_slots = self.funcs.pop().unwrap_or(0);
        Ok(())
    }

    /// Records a store into `target` for [`FnOnly`].
    fn write(&mut self, target: &Node, is_fn: bool) {
        if let Expr::Ident(Ident {
            res: Res::Local { binding, .. },
            ..
        }) = target.kind
            && !is_fn
        {
            self.not_fn(binding);
        }
    }

    fn expr(&mut self, node: &mut Node) -> Result<(), Diagnostic> {
        match &mut node.kind {
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Null => {}
            Expr::Ident(id) => id.res = self.lookup(&id.name),
            Expr::Array(items) => {
                for item in items.iter_mut().flatten() {
                    self.expr(item)?;
                }
            }
            Expr::Object(props) => {
                for (_, v) in props {
                    self.expr(v)?;
                }
            }
            Expr::Function(def) => self.function(def)?,
            Expr::Unary(_, a) => self.expr(a)?,
            Expr::Update { target, .. } => {
                self.expr(target)?;
                self.write(target, false);
            }
            Expr::Binary(first, rest) => {
                self.expr(first)?;
                for (_, n) in rest {
                    self.expr(n)?;
                }
            }
            Expr::Logical(first, rest) => {
                self.expr(first)?;
                for (_, n) in rest {
                    self.expr(n)?;
                }
            }
            Expr::Conditional(a, b, c) => {
                self.expr(a)?;
                self.expr(b)?;
                self.expr(c)?;
            }
            Expr::Assign { op, target, value } => {
                self.expr(target)?;
                self.expr(value)?;
                let is_fn = op.is_none() && matches!(value.kind, Expr::Function(_));
                self.write(target, is_fn);
            }
            Expr::Member { object, .. } => self.expr(object)?,
            Expr::Index { object, index } => {
                self.expr(object)?;
                self.expr(index)?;
            }
            Expr::Call { callee, args } => {
                self.expr(callee)?;
                for a in args {
                    self.expr(a)?;
                }
            }
            Expr::Sequence(items) => {
                for item in items {
                    self.expr(item)?;
                }
            }
        }
        Ok(())
    }
}
