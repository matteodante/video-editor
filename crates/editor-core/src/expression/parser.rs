//! Tokens to the syntax tree, then name resolution and reference extraction.
//!
//! A recursive-descent parser with precedence climbing. One counter bounds the depth of the tree
//! it builds (nested parentheses, brackets, blocks, unary chains, member and call chains alike),
//! and runs of left-associative operators stay flat, so no input can make the parser, the
//! resolver, the evaluator or the tree's drop recurse deeply.

use super::ast::*;
use super::lexer::{self, Kw, Lexed, P, Tok, Token};
use super::value::number_to_string;
use super::{Diagnostic, MAX_SOURCE_UNITS, References};

/// The deepest syntax tree accepted.
pub(super) const MAX_NESTING: u32 = 128;

pub(super) fn parse(source: &str) -> Result<(Script, References), Diagnostic> {
    let units = source.encode_utf16().count();
    if units > MAX_SOURCE_UNITS {
        return Err(Diagnostic::whole(format!(
            "SyntaxError: the expression is {units} characters long, at most {MAX_SOURCE_UNITS} are allowed"
        )));
    }
    let Lexed {
        tokens,
        strings,
        line_starts,
    } = lexer::lex(source)?;
    let parens = match_parens(&tokens);
    let mut parser = Parser {
        source,
        tokens,
        strings,
        parens,
        pos: 0,
        depth: 0,
        loops: 0,
        switches: 0,
        prev_end: 0,
    };
    let (body, functions) = parser.statements(None)?;
    let mut script = Script {
        body,
        scope: Scope {
            lexical: Vec::new(),
            functions,
        },
        num_slots: 0,
        line_starts,
    };
    let bindings = super::resolve::resolve(&mut script)?;
    let references = super::references::extract(&script, &bindings);
    Ok((script, references))
}

/// For each `(` token, the index of its `)` (for arrow-function lookahead), `usize::MAX` if
/// unmatched.
fn match_parens(tokens: &[Token]) -> Vec<usize> {
    let mut out = vec![usize::MAX; tokens.len()];
    let mut stack = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        match t.kind {
            Tok::P(P::LParen) => stack.push(i),
            Tok::P(P::RParen) => {
                if let Some(open) = stack.pop()
                    && let Some(slot) = out.get_mut(open)
                {
                    *slot = i;
                }
            }
            _ => {}
        }
    }
    out
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    strings: Vec<String>,
    parens: Vec<usize>,
    pos: usize,
    depth: u32,
    loops: u32,
    switches: u32,
    prev_end: u32,
}

type PResult<T> = Result<T, Diagnostic>;

fn binary_op(kind: Tok) -> Option<(Op, u8)> {
    use BinaryOp as B;
    let Tok::P(p) = kind else { return None };
    Some(match p {
        P::QuestionQuestion => (Op::Logical(LogicalOp::Nullish), 1),
        P::OrOr => (Op::Logical(LogicalOp::Or), 1),
        P::AndAnd => (Op::Logical(LogicalOp::And), 2),
        P::Pipe => (Op::Binary(B::BitOr), 3),
        P::Caret => (Op::Binary(B::BitXor), 4),
        P::Amp => (Op::Binary(B::BitAnd), 5),
        P::Eq => (Op::Binary(B::Eq), 6),
        P::Ne => (Op::Binary(B::Ne), 6),
        P::StrictEq => (Op::Binary(B::StrictEq), 6),
        P::StrictNe => (Op::Binary(B::StrictNe), 6),
        P::Lt => (Op::Binary(B::Lt), 7),
        P::Le => (Op::Binary(B::Le), 7),
        P::Gt => (Op::Binary(B::Gt), 7),
        P::Ge => (Op::Binary(B::Ge), 7),
        P::Shl => (Op::Binary(B::Shl), 8),
        P::Shr => (Op::Binary(B::Shr), 8),
        P::UShr => (Op::Binary(B::UShr), 8),
        P::Plus => (Op::Binary(B::Add), 9),
        P::Minus => (Op::Binary(B::Sub), 9),
        P::Star => (Op::Binary(B::Mul), 10),
        P::Slash => (Op::Binary(B::Div), 10),
        P::Percent => (Op::Binary(B::Rem), 10),
        P::Pow => (Op::Binary(B::Pow), 11),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Op {
    Binary(BinaryOp),
    Logical(LogicalOp),
}

fn binary_prec(op: BinaryOp) -> u8 {
    use BinaryOp as B;
    match op {
        B::BitOr => 3,
        B::BitXor => 4,
        B::BitAnd => 5,
        B::Eq | B::Ne | B::StrictEq | B::StrictNe => 6,
        B::Lt | B::Le | B::Gt | B::Ge => 7,
        B::Shl | B::Shr | B::UShr => 8,
        B::Add | B::Sub => 9,
        B::Mul | B::Div | B::Rem => 10,
        B::Pow => 11,
    }
}

fn logical_prec(op: LogicalOp) -> u8 {
    match op {
        LogicalOp::And => 2,
        LogicalOp::Or | LogicalOp::Nullish => 1,
    }
}

fn assign_op(kind: Tok) -> Option<Option<BinaryOp>> {
    use BinaryOp as B;
    let Tok::P(p) = kind else { return None };
    Some(match p {
        P::Assign => None,
        P::PlusAssign => Some(B::Add),
        P::MinusAssign => Some(B::Sub),
        P::StarAssign => Some(B::Mul),
        P::SlashAssign => Some(B::Div),
        P::PercentAssign => Some(B::Rem),
        P::PowAssign => Some(B::Pow),
        P::AmpAssign => Some(B::BitAnd),
        P::PipeAssign => Some(B::BitOr),
        P::CaretAssign => Some(B::BitXor),
        P::ShlAssign => Some(B::Shl),
        P::ShrAssign => Some(B::Shr),
        P::UShrAssign => Some(B::UShr),
        _ => return None,
    })
}

fn is_place(node: &Node) -> bool {
    matches!(
        node.kind,
        Expr::Ident(_) | Expr::Member { .. } | Expr::Index { .. }
    )
}

fn keyword_text(kw: Kw) -> &'static str {
    match kw {
        Kw::Var => "var",
        Kw::Let => "let",
        Kw::Const => "const",
        Kw::Function => "function",
        Kw::Return => "return",
        Kw::If => "if",
        Kw::Else => "else",
        Kw::For => "for",
        Kw::While => "while",
        Kw::Do => "do",
        Kw::Break => "break",
        Kw::Continue => "continue",
        Kw::Switch => "switch",
        Kw::Case => "case",
        Kw::Default => "default",
        Kw::Try => "try",
        Kw::Catch => "catch",
        Kw::Finally => "finally",
        Kw::Throw => "throw",
        Kw::True => "true",
        Kw::False => "false",
        Kw::Null => "null",
        Kw::Typeof => "typeof",
        Kw::Void => "void",
        Kw::Delete => "delete",
        Kw::New => "new",
        Kw::This => "this",
        Kw::Class => "class",
        Kw::In => "in",
        Kw::Instanceof => "instanceof",
        Kw::With => "with",
        Kw::Yield => "yield",
        Kw::Import => "import",
        Kw::Export => "export",
        Kw::Extends => "extends",
        Kw::Super => "super",
        Kw::Debugger => "debugger",
        Kw::Enum => "enum",
    }
}

impl<'a> Parser<'a> {
    fn tok(&self) -> Token {
        self.peek_at(0)
    }

    fn peek_at(&self, ahead: usize) -> Token {
        match self.tokens.get(self.pos + ahead) {
            Some(t) => *t,
            None => self.eof(),
        }
    }

    fn eof(&self) -> Token {
        self.tokens.last().copied().unwrap_or(Token {
            kind: Tok::Eof,
            span: Span::default(),
            line: 1,
            column: 1,
            newline_before: false,
            bytes: (0, 0),
        })
    }

    fn advance(&mut self) -> Token {
        let t = self.tok();
        if !matches!(t.kind, Tok::Eof) {
            self.pos += 1;
        }
        self.prev_end = t.span.end;
        t
    }

    fn is(&self, p: P) -> bool {
        self.tok().kind == Tok::P(p)
    }

    fn is_kw(&self, kw: Kw) -> bool {
        self.tok().kind == Tok::Kw(kw)
    }

    fn eat(&mut self, p: P) -> bool {
        if self.is(p) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: P) -> PResult<Token> {
        if self.is(p) {
            Ok(self.advance())
        } else {
            Err(self.unexpected(self.tok()))
        }
    }

    fn text(&self, t: Token) -> &'a str {
        self.source
            .get(t.bytes.0 as usize..t.bytes.1 as usize)
            .unwrap_or("")
    }

    fn error_at(&self, t: Token, message: impl AsRef<str>) -> Diagnostic {
        lexer::diagnostic(
            format!("SyntaxError: {}", message.as_ref()),
            t.span,
            t.line,
            t.column,
        )
    }

    fn unexpected(&self, t: Token) -> Diagnostic {
        let message = match t.kind {
            Tok::Eof => "Unexpected end of input".to_owned(),
            Tok::Num(_) => "Unexpected number".to_owned(),
            Tok::Str(_) => "Unexpected string".to_owned(),
            Tok::Ident => format!("Unexpected identifier '{}'", self.text(t)),
            Tok::Kw(kw) => return self.keyword_error(t, kw),
            Tok::P(P::QuestionDot) => "optional chaining (?.) is not supported".to_owned(),
            Tok::P(P::Ellipsis) => "spread syntax (...) is not supported".to_owned(),
            Tok::P(p) => format!("Unexpected token '{}'", p.text()),
        };
        self.error_at(t, message)
    }

    fn keyword_error(&self, t: Token, kw: Kw) -> Diagnostic {
        let message = match kw {
            Kw::New => "'new' is not supported in expressions".to_owned(),
            Kw::This => "'this' is not supported in expressions".to_owned(),
            Kw::Class | Kw::Extends | Kw::Super => {
                "classes are not supported in expressions".to_owned()
            }
            Kw::Delete
            | Kw::In
            | Kw::Instanceof
            | Kw::With
            | Kw::Yield
            | Kw::Import
            | Kw::Export
            | Kw::Debugger
            | Kw::Enum => format!("'{}' is not supported in expressions", keyword_text(kw)),
            _ => format!("Unexpected token '{}'", keyword_text(kw)),
        };
        self.error_at(t, message)
    }

    /// Enters one level of the tree; deeper than [`MAX_NESTING`] is an error.
    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(self.error_at(self.tok(), "the expression is nested too deeply"));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn span_from(&self, start: Token) -> Span {
        Span {
            start: start.span.start,
            end: self.prev_end.max(start.span.start),
        }
    }

    /// Statement terminator with automatic semicolon insertion.
    fn semicolon(&mut self) -> PResult<()> {
        if self.eat(P::Semi) {
            return Ok(());
        }
        let t = self.tok();
        if t.newline_before || matches!(t.kind, Tok::Eof | Tok::P(P::RBrace)) {
            Ok(())
        } else {
            Err(self.unexpected(t))
        }
    }

    // ---- statements ----

    /// Statements up to `}` (or the end), with function declarations moved out to be hoisted.
    fn statements(&mut self, until: Option<P>) -> PResult<(Vec<Stmt>, Vec<FnDecl>)> {
        let mut body = Vec::new();
        let mut functions = Vec::new();
        loop {
            match (self.tok().kind, until) {
                (Tok::Eof, None) => break,
                (Tok::P(p), Some(end)) if p == end => break,
                (Tok::Eof, Some(_)) => return Err(self.unexpected(self.tok())),
                _ => {}
            }
            self.statement_into(&mut body, &mut functions)?;
        }
        Ok((body, functions))
    }

    fn statement_into(&mut self, body: &mut Vec<Stmt>, functions: &mut Vec<FnDecl>) -> PResult<()> {
        if self.is_kw(Kw::Function) {
            self.enter()?;
            let start = self.advance();
            let name_tok = self.tok();
            if name_tok.kind != Tok::Ident {
                return Err(self.unexpected(name_tok));
            }
            self.advance();
            let mut def = self.function_rest(Some(self.text(name_tok).to_owned()), start)?;
            def.self_slot = None;
            functions.push(FnDecl {
                name: self.text(name_tok).to_owned(),
                span: name_tok.span,
                slot: 0,
                def,
            });
            self.leave();
            return Ok(());
        }
        body.push(self.statement()?);
        Ok(())
    }

    /// One statement. Each kind is parsed by its own function so this recursive frame stays
    /// small in unoptimised builds.
    fn statement(&mut self) -> PResult<Stmt> {
        self.enter()?;
        let t = self.tok();
        let stmt = match t.kind {
            Tok::P(P::LBrace) => self.block_statement(),
            Tok::P(P::Semi) => {
                self.advance();
                Ok(Stmt::Empty)
            }
            Tok::Kw(Kw::Var) => self.declaration_statement(DeclKind::Var),
            Tok::Kw(Kw::Let) => self.declaration_statement(DeclKind::Let),
            Tok::Kw(Kw::Const) => self.declaration_statement(DeclKind::Const),
            Tok::Kw(Kw::If) => self.if_statement(),
            Tok::Kw(Kw::For) => self.for_statement(),
            Tok::Kw(Kw::While) => self.while_statement(t),
            Tok::Kw(Kw::Do) => self.do_statement(t),
            Tok::Kw(Kw::Break | Kw::Continue) => self.jump_statement(t),
            Tok::Kw(Kw::Return) => self.return_statement(t),
            Tok::Kw(Kw::Throw) => self.throw_statement(t),
            Tok::Kw(Kw::Switch) => self.switch_statement(),
            Tok::Kw(Kw::Try) => self.try_statement(),
            Tok::Kw(Kw::Function) => Err(self.error_at(
                t,
                "function declarations are allowed only at the top level of a block or function",
            )),
            Tok::Ident if self.peek_at(1).kind == Tok::P(P::Colon) => {
                Err(self.error_at(t, "labels are not supported in expressions"))
            }
            _ => self.expression_statement(),
        };
        self.leave();
        stmt
    }

    fn block_statement(&mut self) -> PResult<Stmt> {
        Ok(Stmt::Block(Box::new(self.block()?)))
    }

    fn expression_statement(&mut self) -> PResult<Stmt> {
        let e = self.expression()?;
        self.semicolon()?;
        Ok(Stmt::Expr(e))
    }

    fn while_statement(&mut self, t: Token) -> PResult<Stmt> {
        self.advance();
        self.expect(P::LParen)?;
        let test = self.expression()?;
        self.expect(P::RParen)?;
        let body = self.loop_body()?;
        Ok(Stmt::While {
            span: t.span,
            test: Box::new(test),
            body: Box::new(body),
        })
    }

    fn do_statement(&mut self, t: Token) -> PResult<Stmt> {
        self.advance();
        let body = self.loop_body()?;
        if !self.is_kw(Kw::While) {
            return Err(self.unexpected(self.tok()));
        }
        self.advance();
        self.expect(P::LParen)?;
        let test = self.expression()?;
        self.expect(P::RParen)?;
        self.eat(P::Semi);
        Ok(Stmt::DoWhile {
            span: t.span,
            body: Box::new(body),
            test: Box::new(test),
        })
    }

    /// `break` or `continue`.
    fn jump_statement(&mut self, t: Token) -> PResult<Stmt> {
        let is_break = t.kind == Tok::Kw(Kw::Break);
        self.advance();
        let next = self.tok();
        if next.kind == Tok::Ident && !next.newline_before {
            return Err(self.error_at(next, "labels are not supported in expressions"));
        }
        if is_break && self.loops == 0 && self.switches == 0 {
            return Err(self.error_at(t, "Illegal break statement"));
        }
        if !is_break && self.loops == 0 {
            return Err(self.error_at(
                t,
                "Illegal continue statement: no surrounding iteration statement",
            ));
        }
        self.semicolon()?;
        Ok(if is_break {
            Stmt::Break
        } else {
            Stmt::Continue
        })
    }

    fn return_statement(&mut self, t: Token) -> PResult<Stmt> {
        self.advance();
        let next = self.tok();
        let value = if next.newline_before
            || matches!(next.kind, Tok::Eof | Tok::P(P::Semi) | Tok::P(P::RBrace))
        {
            None
        } else {
            Some(Box::new(self.expression()?))
        };
        self.semicolon()?;
        Ok(Stmt::Return(value, self.span_from(t)))
    }

    fn throw_statement(&mut self, t: Token) -> PResult<Stmt> {
        self.advance();
        let next = self.tok();
        if next.newline_before {
            return Err(self.error_at(next, "Illegal newline after throw"));
        }
        let value = self.expression()?;
        self.semicolon()?;
        Ok(Stmt::Throw(Box::new(value), self.span_from(t)))
    }

    fn loop_body(&mut self) -> PResult<Stmt> {
        self.loops += 1;
        let body = self.statement();
        self.loops = self.loops.saturating_sub(1);
        body
    }

    fn block(&mut self) -> PResult<Block> {
        self.expect(P::LBrace)?;
        let (body, functions) = self.statements(Some(P::RBrace))?;
        self.expect(P::RBrace)?;
        Ok(Block {
            scope: Scope {
                lexical: Vec::new(),
                functions,
            },
            body,
        })
    }

    fn binding(&mut self) -> PResult<Binding> {
        let t = self.tok();
        match t.kind {
            Tok::Ident => {
                self.advance();
                Ok(Binding {
                    name: self.text(t).to_owned(),
                    span: t.span,
                    slot: 0,
                })
            }
            Tok::P(P::LBracket | P::LBrace) => {
                Err(self.error_at(t, "destructuring is not supported in expressions"))
            }
            _ => Err(self.unexpected(t)),
        }
    }

    fn declaration_statement(&mut self, kind: DeclKind) -> PResult<Stmt> {
        self.advance();
        let items = self.declarators(kind)?;
        self.semicolon()?;
        Ok(Stmt::Decl(kind, items))
    }

    fn declarators(&mut self, kind: DeclKind) -> PResult<Vec<Declarator>> {
        let mut items = Vec::new();
        loop {
            let target = self.binding()?;
            let init = if self.eat(P::Assign) {
                Some(self.assignment()?)
            } else {
                None
            };
            if kind == DeclKind::Const && init.is_none() {
                return Err(self.error_at(self.tok(), "Missing initializer in const declaration"));
            }
            items.push(Declarator { target, init });
            if !self.eat(P::Comma) {
                break;
            }
        }
        Ok(items)
    }

    fn if_statement(&mut self) -> PResult<Stmt> {
        let mut branches = Vec::new();
        let mut otherwise = None;
        loop {
            self.advance();
            self.expect(P::LParen)?;
            let test = self.expression()?;
            self.expect(P::RParen)?;
            let body = self.statement()?;
            branches.push((test, body));
            if !self.is_kw(Kw::Else) {
                break;
            }
            self.advance();
            if self.is_kw(Kw::If) {
                continue;
            }
            otherwise = Some(Box::new(self.statement()?));
            break;
        }
        Ok(Stmt::If {
            branches,
            otherwise,
        })
    }

    fn is_of(&self) -> bool {
        let t = self.tok();
        t.kind == Tok::Ident && self.text(t) == "of"
    }

    fn for_statement(&mut self) -> PResult<Stmt> {
        let keyword = self.advance();
        self.expect(P::LParen)?;
        let decl = match self.tok().kind {
            Tok::Kw(Kw::Var) => Some(DeclKind::Var),
            Tok::Kw(Kw::Let) => Some(DeclKind::Let),
            Tok::Kw(Kw::Const) => Some(DeclKind::Const),
            _ => None,
        };
        let init = if let Some(kind) = decl {
            self.advance();
            let target = self.binding()?;
            if self.is_of() {
                self.advance();
                return self.for_of_rest(keyword, ForTarget::Decl(kind, target));
            }
            if self.is_kw(Kw::In) {
                return Err(self.error_at(
                    self.tok(),
                    "for...in is not supported; use for...of or Object.keys",
                ));
            }
            let init = if self.eat(P::Assign) {
                Some(self.assignment()?)
            } else {
                None
            };
            if kind == DeclKind::Const && init.is_none() {
                return Err(self.error_at(self.tok(), "Missing initializer in const declaration"));
            }
            let mut items = vec![Declarator { target, init }];
            if self.eat(P::Comma) {
                items.extend(self.declarators(kind)?);
            }
            Some(Box::new(Stmt::Decl(kind, items)))
        } else if self.is(P::Semi) {
            None
        } else {
            let e = self.expression()?;
            if self.is_of() {
                if !is_place(&e) {
                    return Err(lexer::diagnostic(
                        "SyntaxError: Invalid left-hand side in for-of loop".to_owned(),
                        e.span,
                        self.tok().line,
                        self.tok().column,
                    ));
                }
                self.advance();
                return self.for_of_rest(keyword, ForTarget::Place(e));
            }
            if self.is_kw(Kw::In) {
                return Err(self.error_at(
                    self.tok(),
                    "for...in is not supported; use for...of or Object.keys",
                ));
            }
            Some(Box::new(Stmt::Expr(e)))
        };
        self.expect(P::Semi)?;
        let test = if self.is(P::Semi) {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(P::Semi)?;
        let update = if self.is(P::RParen) {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(P::RParen)?;
        let body = self.loop_body()?;
        Ok(Stmt::For {
            span: keyword.span,
            scope: Box::default(),
            init,
            test: test.map(Box::new),
            update: update.map(Box::new),
            body: Box::new(body),
        })
    }

    fn for_of_rest(&mut self, keyword: Token, target: ForTarget) -> PResult<Stmt> {
        let iterable = self.assignment()?;
        self.expect(P::RParen)?;
        let body = self.loop_body()?;
        Ok(Stmt::ForOf {
            span: keyword.span,
            scope: Box::default(),
            target: Box::new(target),
            iterable: Box::new(iterable),
            body: Box::new(body),
        })
    }

    fn switch_statement(&mut self) -> PResult<Stmt> {
        self.advance();
        self.expect(P::LParen)?;
        let discriminant = self.expression()?;
        self.expect(P::RParen)?;
        self.expect(P::LBrace)?;
        let mut cases: Vec<Case> = Vec::new();
        let mut functions = Vec::new();
        let mut has_default = false;
        self.switches += 1;
        while !self.is(P::RBrace) {
            let t = self.tok();
            let test = match t.kind {
                Tok::Kw(Kw::Case) => {
                    self.advance();
                    Some(self.expression()?)
                }
                Tok::Kw(Kw::Default) => {
                    self.advance();
                    if has_default {
                        return Err(
                            self.error_at(t, "More than one default clause in switch statement")
                        );
                    }
                    has_default = true;
                    None
                }
                _ => return Err(self.unexpected(t)),
            };
            self.expect(P::Colon)?;
            let mut body = Vec::new();
            while !(self.is(P::RBrace) || self.is_kw(Kw::Case) || self.is_kw(Kw::Default)) {
                if matches!(self.tok().kind, Tok::Eof) {
                    return Err(self.unexpected(self.tok()));
                }
                self.statement_into(&mut body, &mut functions)?;
            }
            cases.push(Case { test, body });
        }
        self.switches = self.switches.saturating_sub(1);
        self.expect(P::RBrace)?;
        Ok(Stmt::Switch {
            scope: Box::new(Scope {
                lexical: Vec::new(),
                functions,
            }),
            discriminant: Box::new(discriminant),
            cases,
        })
    }

    fn try_statement(&mut self) -> PResult<Stmt> {
        let t = self.advance();
        let block = self.block()?;
        let catch = if self.is_kw(Kw::Catch) {
            self.advance();
            let param = if self.eat(P::LParen) {
                let b = self.binding()?;
                self.expect(P::RParen)?;
                Some(b)
            } else {
                None
            };
            Some(Box::new(Catch {
                param,
                block: self.block()?,
            }))
        } else {
            None
        };
        let finally = if self.is_kw(Kw::Finally) {
            self.advance();
            Some(Box::new(self.block()?))
        } else {
            None
        };
        if catch.is_none() && finally.is_none() {
            return Err(self.error_at(t, "Missing catch or finally after try"));
        }
        Ok(Stmt::Try {
            block: Box::new(block),
            catch,
            finally,
        })
    }

    // ---- functions ----

    /// Parameters and body after `function name?`.
    fn function_rest(&mut self, name: Option<String>, start: Token) -> PResult<FunctionDef> {
        self.expect(P::LParen)?;
        let mut params = Vec::new();
        while !self.is(P::RParen) {
            if self.is(P::Ellipsis) {
                return Err(self.error_at(self.tok(), "rest parameters are not supported"));
            }
            params.push(self.binding()?);
            if self.is(P::Assign) {
                return Err(self.error_at(self.tok(), "default parameters are not supported"));
            }
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RParen)?;
        let body = self.function_body()?;
        Ok(FunctionDef {
            self_slot: name.as_ref().map(|_| 0),
            name,
            params,
            body: FnBody::Block(body.0),
            scope: Scope {
                lexical: Vec::new(),
                functions: body.1,
            },
            num_slots: 0,
            span: self.span_from(start),
        })
    }

    /// A function body counts as a nesting level of its own: parsing and resolving a function
    /// takes more stack than other nesting.
    fn function_body(&mut self) -> PResult<(Vec<Stmt>, Vec<FnDecl>)> {
        self.expect(P::LBrace)?;
        self.enter()?;
        let saved = (self.loops, self.switches);
        self.loops = 0;
        self.switches = 0;
        let body = self.statements(Some(P::RBrace));
        (self.loops, self.switches) = saved;
        self.leave();
        let body = body?;
        self.expect(P::RBrace)?;
        Ok(body)
    }

    fn arrow_start(&self) -> bool {
        let t = self.tok();
        match t.kind {
            Tok::Ident => {
                let next = self.peek_at(1);
                next.kind == Tok::P(P::Arrow) && !next.newline_before
            }
            Tok::P(P::LParen) => {
                let close = self.parens.get(self.pos).copied().unwrap_or(usize::MAX);
                close != usize::MAX
                    && self
                        .tokens
                        .get(close + 1)
                        .is_some_and(|n| n.kind == Tok::P(P::Arrow) && !n.newline_before)
            }
            _ => false,
        }
    }

    fn arrow(&mut self) -> PResult<Node> {
        let start = self.tok();
        let mut params = Vec::new();
        if start.kind == Tok::Ident {
            params.push(self.binding()?);
        } else {
            self.expect(P::LParen)?;
            while !self.is(P::RParen) {
                if self.is(P::Ellipsis) {
                    return Err(self.error_at(self.tok(), "rest parameters are not supported"));
                }
                params.push(self.binding()?);
                if self.is(P::Assign) {
                    return Err(self.error_at(self.tok(), "default parameters are not supported"));
                }
                if !self.eat(P::Comma) {
                    break;
                }
            }
            self.expect(P::RParen)?;
        }
        self.expect(P::Arrow)?;
        let (body, functions) = if self.is(P::LBrace) {
            let (stmts, functions) = self.function_body()?;
            (FnBody::Block(stmts), functions)
        } else {
            let saved = (self.loops, self.switches);
            self.loops = 0;
            self.switches = 0;
            let e = self.assignment();
            (self.loops, self.switches) = saved;
            (FnBody::Expr(Box::new(e?)), Vec::new())
        };
        let span = self.span_from(start);
        Ok(Node {
            kind: Expr::Function(Box::new(FunctionDef {
                name: None,
                params,
                body,
                scope: Scope {
                    lexical: Vec::new(),
                    functions,
                },
                num_slots: 0,
                self_slot: None,
                span,
            })),
            span,
        })
    }

    // ---- expressions ----

    fn expression(&mut self) -> PResult<Node> {
        let first = self.assignment()?;
        if !self.is(P::Comma) {
            return Ok(first);
        }
        let start = first.span;
        let mut items = vec![first];
        while self.eat(P::Comma) {
            items.push(self.assignment()?);
        }
        let end = items.last().map_or(start, |n| n.span);
        Ok(Node {
            kind: Expr::Sequence(items),
            span: start.to(end),
        })
    }

    fn assignment(&mut self) -> PResult<Node> {
        self.enter()?;
        let node = if self.arrow_start() {
            self.arrow()?
        } else {
            let start = self.tok();
            let lhs = self.conditional()?;
            match assign_op(self.tok().kind) {
                Some(op) => {
                    if !is_place(&lhs) {
                        return Err(lexer::diagnostic(
                            "SyntaxError: Invalid left-hand side in assignment".to_owned(),
                            lhs.span,
                            start.line,
                            start.column,
                        ));
                    }
                    self.advance();
                    let value = self.assignment()?;
                    Node {
                        span: lhs.span.to(value.span),
                        kind: Expr::Assign {
                            op,
                            target: Box::new(lhs),
                            value: Box::new(value),
                        },
                    }
                }
                None => lhs,
            }
        };
        self.leave();
        Ok(node)
    }

    fn conditional(&mut self) -> PResult<Node> {
        let test = self.binary(0)?;
        if !self.eat(P::Question) {
            return Ok(test);
        }
        let yes = self.assignment()?;
        self.expect(P::Colon)?;
        let no = self.assignment()?;
        Ok(Node {
            span: test.span.to(no.span),
            kind: Expr::Conditional(Box::new(test), Box::new(yes), Box::new(no)),
        })
    }

    fn binary(&mut self, min_prec: u8) -> PResult<Node> {
        let unary_lhs = matches!(
            self.tok().kind,
            Tok::P(P::Not | P::Minus | P::Plus | P::Tilde | P::Inc | P::Dec)
                | Tok::Kw(Kw::Typeof | Kw::Void)
        );
        let mut lhs = self.unary()?;
        let mut first = true;
        loop {
            let t = self.tok();
            if matches!(t.kind, Tok::Kw(Kw::In | Kw::Instanceof)) {
                return Err(self.unexpected(t));
            }
            let Some((op, prec)) = binary_op(t.kind) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.advance();
            let is_pow = matches!(op, Op::Binary(BinaryOp::Pow));
            if is_pow && first && unary_lhs {
                return Err(self.error_at(
                    t,
                    "Unary operator used immediately before exponentiation expression; add parentheses",
                ));
            }
            self.enter()?;
            let rhs = if is_pow {
                self.binary(prec)?
            } else {
                self.binary(prec + 1)?
            };
            self.leave();
            lhs = join(lhs, op, prec, rhs);
            first = false;
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Node> {
        let t = self.tok();
        let op = match t.kind {
            Tok::P(P::Not) => Some(UnaryOp::Not),
            Tok::P(P::Minus) => Some(UnaryOp::Neg),
            Tok::P(P::Plus) => Some(UnaryOp::Plus),
            Tok::P(P::Tilde) => Some(UnaryOp::BitNot),
            Tok::Kw(Kw::Typeof) => Some(UnaryOp::TypeOf),
            Tok::Kw(Kw::Void) => Some(UnaryOp::Void),
            Tok::P(P::Inc | P::Dec) => {
                self.advance();
                self.enter()?;
                let target = self.unary()?;
                self.leave();
                if !is_place(&target) {
                    return Err(lexer::diagnostic(
                        "SyntaxError: Invalid left-hand side expression in prefix operation"
                            .to_owned(),
                        target.span,
                        t.line,
                        t.column,
                    ));
                }
                return Ok(Node {
                    span: t.span.to(target.span),
                    kind: Expr::Update {
                        increment: t.kind == Tok::P(P::Inc),
                        prefix: true,
                        target: Box::new(target),
                    },
                });
            }
            Tok::Kw(Kw::Delete) => return Err(self.unexpected(t)),
            _ => None,
        };
        let Some(op) = op else {
            return self.postfix();
        };
        self.advance();
        self.enter()?;
        let operand = self.unary()?;
        self.leave();
        Ok(Node {
            span: t.span.to(operand.span),
            kind: Expr::Unary(op, Box::new(operand)),
        })
    }

    fn postfix(&mut self) -> PResult<Node> {
        let node = self.call_member()?;
        let t = self.tok();
        if matches!(t.kind, Tok::P(P::Inc | P::Dec)) && !t.newline_before {
            if !is_place(&node) {
                return Err(
                    self.error_at(t, "Invalid left-hand side expression in postfix operation")
                );
            }
            self.advance();
            return Ok(Node {
                span: node.span.to(t.span),
                kind: Expr::Update {
                    increment: t.kind == Tok::P(P::Inc),
                    prefix: false,
                    target: Box::new(node),
                },
            });
        }
        Ok(node)
    }

    fn call_member(&mut self) -> PResult<Node> {
        let saved = self.depth;
        let mut node = self.primary()?;
        loop {
            let t = self.tok();
            match t.kind {
                Tok::P(P::Dot) => {
                    self.enter()?;
                    self.advance();
                    let name_tok = self.tok();
                    if !matches!(name_tok.kind, Tok::Ident | Tok::Kw(_)) {
                        return Err(self.unexpected(name_tok));
                    }
                    self.advance();
                    let name = self.text(name_tok).to_owned();
                    node = Node {
                        span: node.span.to(name_tok.span),
                        kind: Expr::Member {
                            object: Box::new(node),
                            atom: Atom::from_name(&name),
                            name,
                        },
                    };
                }
                Tok::P(P::LBracket) => {
                    self.enter()?;
                    self.advance();
                    let index = self.expression()?;
                    let close = self.expect(P::RBracket)?;
                    node = Node {
                        span: node.span.to(close.span),
                        kind: Expr::Index {
                            object: Box::new(node),
                            index: Box::new(index),
                        },
                    };
                }
                Tok::P(P::LParen) => {
                    self.enter()?;
                    self.advance();
                    let mut args = Vec::new();
                    while !self.is(P::RParen) {
                        if self.is(P::Ellipsis) {
                            return Err(self.unexpected(self.tok()));
                        }
                        args.push(self.assignment()?);
                        if !self.eat(P::Comma) {
                            break;
                        }
                    }
                    let close = self.expect(P::RParen)?;
                    node = Node {
                        span: node.span.to(close.span),
                        kind: Expr::Call {
                            callee: Box::new(node),
                            args,
                        },
                    };
                }
                Tok::P(P::QuestionDot) => return Err(self.unexpected(t)),
                _ => break,
            }
        }
        self.depth = saved;
        Ok(node)
    }

    fn primary(&mut self) -> PResult<Node> {
        let t = self.tok();
        let kind = match t.kind {
            Tok::Num(x) => {
                self.advance();
                Expr::Num(x)
            }
            Tok::Str(i) => {
                self.advance();
                Expr::Str(
                    self.strings
                        .get_mut(i as usize)
                        .map(std::mem::take)
                        .unwrap_or_default(),
                )
            }
            Tok::Kw(Kw::True) => {
                self.advance();
                Expr::Bool(true)
            }
            Tok::Kw(Kw::False) => {
                self.advance();
                Expr::Bool(false)
            }
            Tok::Kw(Kw::Null) => {
                self.advance();
                Expr::Null
            }
            Tok::Ident => {
                self.advance();
                Expr::Ident(Ident {
                    name: self.text(t).to_owned(),
                    res: Res::Pending,
                })
            }
            Tok::P(P::LParen) => {
                self.advance();
                self.enter()?;
                let inner = self.expression()?;
                self.leave();
                self.expect(P::RParen)?;
                return Ok(Node {
                    kind: inner.kind,
                    span: self.span_from(t),
                });
            }
            Tok::P(P::LBracket) => self.array_literal()?,
            Tok::P(P::LBrace) => self.object_literal()?,
            Tok::Kw(Kw::Function) => {
                self.advance();
                let name = if self.tok().kind == Tok::Ident {
                    let n = self.advance();
                    Some(self.text(n).to_owned())
                } else {
                    None
                };
                Expr::Function(Box::new(self.function_rest(name, t)?))
            }
            Tok::P(P::Slash | P::SlashAssign) => {
                return Err(
                    self.error_at(t, "regular expressions are not supported in expressions")
                );
            }
            _ => return Err(self.unexpected(t)),
        };
        Ok(Node {
            kind,
            span: self.span_from(t),
        })
    }

    fn array_literal(&mut self) -> PResult<Expr> {
        self.advance();
        self.enter()?;
        let items = self.array_items();
        self.leave();
        Ok(Expr::Array(items?))
    }

    fn array_items(&mut self) -> PResult<Vec<Option<Node>>> {
        let mut items = Vec::new();
        loop {
            if self.is(P::RBracket) {
                break;
            }
            if self.is(P::Comma) {
                self.advance();
                items.push(None);
                continue;
            }
            if self.is(P::Ellipsis) {
                return Err(self.unexpected(self.tok()));
            }
            items.push(Some(self.assignment()?));
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RBracket)?;
        Ok(items)
    }

    fn object_literal(&mut self) -> PResult<Expr> {
        self.advance();
        self.enter()?;
        let props = self.object_props();
        self.leave();
        Ok(Expr::Object(props?))
    }

    fn object_props(&mut self) -> PResult<Vec<(String, Node)>> {
        let mut props = Vec::new();
        while !self.is(P::RBrace) {
            let t = self.tok();
            let key = match t.kind {
                Tok::Ident | Tok::Kw(_) => self.text(t).to_owned(),
                Tok::Str(i) => self.strings.get(i as usize).cloned().unwrap_or_default(),
                Tok::Num(x) => number_to_string(x),
                Tok::P(P::LBracket) => {
                    return Err(self.error_at(t, "computed property names are not supported"));
                }
                _ => return Err(self.unexpected(t)),
            };
            self.advance();
            if t.kind == Tok::Ident && (self.is(P::Comma) || self.is(P::RBrace)) {
                props.push((
                    key.clone(),
                    Node {
                        kind: Expr::Ident(Ident {
                            name: key,
                            res: Res::Pending,
                        }),
                        span: t.span,
                    },
                ));
            } else {
                if self.is(P::LParen) {
                    return Err(self.error_at(
                        self.tok(),
                        "method shorthand is not supported; write name: function () {}",
                    ));
                }
                self.expect(P::Colon)?;
                props.push((key, self.assignment()?));
            }
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RBrace)?;
        Ok(props)
    }
}

/// Adds `op rhs` to `lhs`, extending a flat chain of the same precedence.
fn join(lhs: Node, op: Op, prec: u8, rhs: Node) -> Node {
    let span = lhs.span.to(rhs.span);
    match (lhs, op) {
        (
            Node {
                kind: Expr::Binary(first, mut rest),
                ..
            },
            Op::Binary(op),
        ) if op != BinaryOp::Pow && rest.first().is_some_and(|(o, _)| binary_prec(*o) == prec) => {
            rest.push((op, rhs));
            Node {
                kind: Expr::Binary(first, rest),
                span,
            }
        }
        (
            Node {
                kind: Expr::Logical(first, mut rest),
                ..
            },
            Op::Logical(op),
        ) if rest.first().is_some_and(|(o, _)| logical_prec(*o) == prec) => {
            rest.push((op, rhs));
            Node {
                kind: Expr::Logical(first, rest),
                span,
            }
        }
        (lhs, Op::Binary(op)) => Node {
            kind: Expr::Binary(Box::new(lhs), vec![(op, rhs)]),
            span,
        },
        (lhs, Op::Logical(op)) => Node {
            kind: Expr::Logical(Box::new(lhs), vec![(op, rhs)]),
            span,
        },
    }
}
