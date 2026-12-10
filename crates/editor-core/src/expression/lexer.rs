//! Source text to tokens. Positions are UTF-16 code units (what a text field's selection uses);
//! lines are 1-based and `\r\n` counts as one line break.

use super::Diagnostic;
use super::ast::Span;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tok {
    Num(f64),
    /// Index into [`Lexed::strings`].
    Str(u32),
    Ident,
    Kw(Kw),
    P(P),
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kw {
    Var,
    Let,
    Const,
    Function,
    Return,
    If,
    Else,
    For,
    While,
    Do,
    Break,
    Continue,
    Switch,
    Case,
    Default,
    Try,
    Catch,
    Finally,
    Throw,
    True,
    False,
    Null,
    Typeof,
    Void,
    Delete,
    New,
    This,
    Class,
    In,
    Instanceof,
    With,
    Yield,
    Import,
    Export,
    Extends,
    Super,
    Debugger,
    Enum,
}

impl Kw {
    fn from_name(name: &str) -> Option<Kw> {
        Some(match name {
            "var" => Kw::Var,
            "let" => Kw::Let,
            "const" => Kw::Const,
            "function" => Kw::Function,
            "return" => Kw::Return,
            "if" => Kw::If,
            "else" => Kw::Else,
            "for" => Kw::For,
            "while" => Kw::While,
            "do" => Kw::Do,
            "break" => Kw::Break,
            "continue" => Kw::Continue,
            "switch" => Kw::Switch,
            "case" => Kw::Case,
            "default" => Kw::Default,
            "try" => Kw::Try,
            "catch" => Kw::Catch,
            "finally" => Kw::Finally,
            "throw" => Kw::Throw,
            "true" => Kw::True,
            "false" => Kw::False,
            "null" => Kw::Null,
            "typeof" => Kw::Typeof,
            "void" => Kw::Void,
            "delete" => Kw::Delete,
            "new" => Kw::New,
            "this" => Kw::This,
            "class" => Kw::Class,
            "in" => Kw::In,
            "instanceof" => Kw::Instanceof,
            "with" => Kw::With,
            "yield" => Kw::Yield,
            "import" => Kw::Import,
            "export" => Kw::Export,
            "extends" => Kw::Extends,
            "super" => Kw::Super,
            "debugger" => Kw::Debugger,
            "enum" => Kw::Enum,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum P {
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Dot,
    Ellipsis,
    Question,
    QuestionQuestion,
    QuestionDot,
    Colon,
    Arrow,
    Assign,
    Eq,
    StrictEq,
    Not,
    Ne,
    StrictNe,
    Lt,
    Le,
    Shl,
    ShlAssign,
    Gt,
    Ge,
    Shr,
    ShrAssign,
    UShr,
    UShrAssign,
    Plus,
    PlusAssign,
    Inc,
    Minus,
    MinusAssign,
    Dec,
    Star,
    StarAssign,
    Pow,
    PowAssign,
    Slash,
    SlashAssign,
    Percent,
    PercentAssign,
    Amp,
    AmpAssign,
    AndAnd,
    Pipe,
    PipeAssign,
    OrOr,
    Caret,
    CaretAssign,
    Tilde,
}

/// Operators by spelling, longest first so the scan is maximal munch.
const PUNCTUATORS: &[(&str, P)] = &[
    (">>>=", P::UShrAssign),
    ("...", P::Ellipsis),
    ("===", P::StrictEq),
    ("!==", P::StrictNe),
    ("**=", P::PowAssign),
    ("<<=", P::ShlAssign),
    (">>=", P::ShrAssign),
    (">>>", P::UShr),
    ("=>", P::Arrow),
    ("==", P::Eq),
    ("!=", P::Ne),
    ("<=", P::Le),
    (">=", P::Ge),
    ("<<", P::Shl),
    (">>", P::Shr),
    ("+=", P::PlusAssign),
    ("-=", P::MinusAssign),
    ("*=", P::StarAssign),
    ("/=", P::SlashAssign),
    ("%=", P::PercentAssign),
    ("&=", P::AmpAssign),
    ("|=", P::PipeAssign),
    ("^=", P::CaretAssign),
    ("++", P::Inc),
    ("--", P::Dec),
    ("**", P::Pow),
    ("&&", P::AndAnd),
    ("||", P::OrOr),
    ("??", P::QuestionQuestion),
    ("{", P::LBrace),
    ("}", P::RBrace),
    ("(", P::LParen),
    (")", P::RParen),
    ("[", P::LBracket),
    ("]", P::RBracket),
    (";", P::Semi),
    (",", P::Comma),
    (".", P::Dot),
    ("?", P::Question),
    (":", P::Colon),
    ("=", P::Assign),
    ("!", P::Not),
    ("<", P::Lt),
    (">", P::Gt),
    ("+", P::Plus),
    ("-", P::Minus),
    ("*", P::Star),
    ("/", P::Slash),
    ("%", P::Percent),
    ("&", P::Amp),
    ("|", P::Pipe),
    ("^", P::Caret),
    ("~", P::Tilde),
];

impl P {
    pub fn text(self) -> &'static str {
        if self == P::QuestionDot {
            return "?.";
        }
        PUNCTUATORS
            .iter()
            .find(|(_, p)| *p == self)
            .map_or("?", |(text, _)| text)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Token {
    pub kind: Tok,
    pub span: Span,
    pub line: u32,
    pub column: u32,
    /// A line terminator separates this token from the previous one (automatic semicolons).
    pub newline_before: bool,
    /// Byte range in the source, for identifier text.
    pub bytes: (u32, u32),
}

pub(super) struct Lexed {
    pub tokens: Vec<Token>,
    pub strings: Vec<String>,
    pub line_starts: Vec<u32>,
}

pub(super) fn diagnostic(message: String, span: Span, line: u32, column: u32) -> Diagnostic {
    Diagnostic {
        message,
        line,
        column,
        start: span.start,
        end: span.end,
    }
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\u{0B}' | '\u{0C}' | ' ' | '\u{A0}' | '\u{FEFF}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '$' || c == '_'
}

fn is_ident_part(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit()
}

struct Lexer<'a> {
    source: &'a str,
    chars: Vec<char>,
    pos: usize,
    byte: u32,
    unit: u32,
    line: u32,
    line_start: u32,
    line_starts: Vec<u32>,
    tokens: Vec<Token>,
    strings: Vec<String>,
}

#[derive(Clone, Copy)]
struct Mark {
    unit: u32,
    byte: u32,
    line: u32,
    column: u32,
}

impl<'a> Lexer<'a> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.pos + ahead).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.get(self.pos).copied()?;
        self.pos += 1;
        self.byte += c.len_utf8() as u32;
        self.unit += c.len_utf16() as u32;
        if is_line_terminator(c) && !(c == '\r' && self.peek(0) == Some('\n')) {
            self.line += 1;
            self.line_start = self.unit;
            self.line_starts.push(self.unit);
        }
        Some(c)
    }

    fn mark(&self) -> Mark {
        Mark {
            unit: self.unit,
            byte: self.byte,
            line: self.line,
            column: self.unit - self.line_start + 1,
        }
    }

    fn error_from(&self, message: &str, from: Mark) -> Diagnostic {
        diagnostic(
            format!("SyntaxError: {message}"),
            Span {
                start: from.unit,
                end: self.unit.max(from.unit),
            },
            from.line,
            from.column,
        )
    }

    /// An error on the single character at the current position.
    fn error_here(&mut self, message: &str) -> Diagnostic {
        let from = self.mark();
        self.bump();
        self.error_from(message, from)
    }

    fn push(&mut self, kind: Tok, from: Mark, newline_before: bool) {
        self.tokens.push(Token {
            kind,
            span: Span {
                start: from.unit,
                end: self.unit,
            },
            line: from.line,
            column: from.column,
            newline_before,
            bytes: (from.byte, self.byte),
        });
    }

    fn run(&mut self) -> Result<(), Diagnostic> {
        let mut newline = false;
        loop {
            let Some(c) = self.peek(0) else {
                let from = self.mark();
                self.push(Tok::Eof, from, newline);
                return Ok(());
            };
            if is_line_terminator(c) {
                newline = true;
                self.bump();
            } else if is_space(c) {
                self.bump();
            } else if c == '/' && self.peek(1) == Some('/') {
                while self.peek(0).is_some_and(|c| !is_line_terminator(c)) {
                    self.bump();
                }
            } else if c == '/' && self.peek(1) == Some('*') {
                let from = self.mark();
                self.bump();
                self.bump();
                loop {
                    match self.peek(0) {
                        None => return Err(self.error_from("unterminated comment", from)),
                        Some('*') if self.peek(1) == Some('/') => {
                            self.bump();
                            self.bump();
                            break;
                        }
                        Some(c) => {
                            newline |= is_line_terminator(c);
                            self.bump();
                        }
                    }
                }
            } else {
                self.token(c, newline)?;
                newline = false;
            }
        }
    }

    fn token(&mut self, c: char, newline: bool) -> Result<(), Diagnostic> {
        let from = self.mark();
        if is_ident_start(c) {
            while self.peek(0).is_some_and(is_ident_part) {
                self.bump();
            }
            let text = self
                .source
                .get(from.byte as usize..self.byte as usize)
                .unwrap_or("");
            let kind = Kw::from_name(text).map_or(Tok::Ident, Tok::Kw);
            self.push(kind, from, newline);
        } else if c.is_ascii_digit()
            || (c == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit()))
        {
            let value = self.number(from)?;
            self.push(Tok::Num(value), from, newline);
        } else if c == '"' || c == '\'' {
            let text = self.string(c, from)?;
            let index = self.strings.len() as u32;
            self.strings.push(text);
            self.push(Tok::Str(index), from, newline);
        } else if c == '`' {
            return Err(self.error_here("template literals are not supported in expressions"));
        } else if c == '?'
            && self.peek(1) == Some('.')
            && !self.peek(2).is_some_and(|d| d.is_ascii_digit())
        {
            self.bump();
            self.bump();
            self.push(Tok::P(P::QuestionDot), from, newline);
        } else {
            let rest = self
                .source
                .get(from.byte as usize..)
                .unwrap_or("")
                .as_bytes();
            let found = PUNCTUATORS
                .iter()
                .find(|(text, _)| rest.starts_with(text.as_bytes()));
            let Some(&(text, p)) = found else {
                return Err(self.error_here("Invalid or unexpected token"));
            };
            for _ in 0..text.len() {
                self.bump();
            }
            self.push(Tok::P(p), from, newline);
        }
        Ok(())
    }

    fn number(&mut self, from: Mark) -> Result<f64, Diagnostic> {
        let radix = match (self.peek(0), self.peek(1)) {
            (Some('0'), Some('x' | 'X')) => 16,
            (Some('0'), Some('o' | 'O')) => 8,
            (Some('0'), Some('b' | 'B')) => 2,
            _ => 10,
        };
        let value = if radix == 10 {
            while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                self.bump();
            }
            if self.peek(0) == Some('.') {
                self.bump();
                while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                    self.bump();
                }
            }
            if matches!(self.peek(0), Some('e' | 'E')) {
                let sign = usize::from(matches!(self.peek(1), Some('+' | '-')));
                if self.peek(1 + sign).is_some_and(|c| c.is_ascii_digit()) {
                    for _ in 0..=sign {
                        self.bump();
                    }
                    while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
                        self.bump();
                    }
                }
            }
            self.source
                .get(from.byte as usize..self.byte as usize)
                .and_then(|text| text.parse::<f64>().ok())
        } else {
            self.bump();
            self.bump();
            let mut value = 0.0f64;
            let mut digits = 0;
            while let Some(d) = self.peek(0).and_then(|c| c.to_digit(radix)) {
                value = value * f64::from(radix) + f64::from(d);
                digits += 1;
                self.bump();
            }
            (digits > 0).then_some(value)
        };
        match value {
            Some(value) if !self.peek(0).is_some_and(is_ident_part) => Ok(value),
            _ => {
                self.bump();
                Err(self.error_from("Invalid or unexpected token", from))
            }
        }
    }

    fn string(&mut self, quote: char, from: Mark) -> Result<String, Diagnostic> {
        self.bump();
        let mut text = String::new();
        let mut pending_high: Option<u32> = None;
        loop {
            let Some(c) = self.peek(0) else {
                return Err(self.error_from("unterminated string literal", from));
            };
            if is_line_terminator(c) && c != '\u{2028}' && c != '\u{2029}' {
                return Err(self.error_from("unterminated string literal", from));
            }
            self.bump();
            if c == quote {
                break;
            }
            if c != '\\' {
                flush_surrogate(&mut text, &mut pending_high);
                text.push(c);
                continue;
            }
            let escape_at = self.mark();
            let Some(e) = self.bump() else {
                return Err(self.error_from("unterminated string literal", from));
            };
            let unit = match e {
                'n' => Some('\n' as u32),
                't' => Some('\t' as u32),
                'r' => Some('\r' as u32),
                'b' => Some(0x08),
                'f' => Some(0x0C),
                'v' => Some(0x0B),
                '0' if !self.peek(0).is_some_and(|d| d.is_ascii_digit()) => Some(0),
                'x' => Some(self.hex_digits(2, escape_at)?),
                'u' if self.peek(0) == Some('{') => {
                    self.bump();
                    let mut code = 0u32;
                    let mut digits = 0;
                    while let Some(d) = self.peek(0).and_then(|c| c.to_digit(16)) {
                        code = code.saturating_mul(16).saturating_add(d);
                        digits += 1;
                        self.bump();
                    }
                    if digits == 0 || code > 0x10FFFF || self.peek(0) != Some('}') {
                        return Err(self.error_from("Invalid Unicode escape sequence", escape_at));
                    }
                    self.bump();
                    Some(code)
                }
                'u' => Some(self.hex_digits(4, escape_at)?),
                '\r' => {
                    if self.peek(0) == Some('\n') {
                        self.bump();
                    }
                    None
                }
                '\n' | '\u{2028}' | '\u{2029}' => None,
                other => Some(other as u32),
            };
            if let Some(unit) = unit {
                push_unit(&mut text, &mut pending_high, unit);
            }
        }
        flush_surrogate(&mut text, &mut pending_high);
        Ok(text)
    }

    fn hex_digits(&mut self, count: usize, escape_at: Mark) -> Result<u32, Diagnostic> {
        let mut value = 0u32;
        for _ in 0..count {
            match self.peek(0).and_then(|c| c.to_digit(16)) {
                Some(d) => {
                    value = value * 16 + d;
                    self.bump();
                }
                None => {
                    return Err(self.error_from("Invalid hexadecimal escape sequence", escape_at));
                }
            }
        }
        Ok(value)
    }
}

/// Appends a UTF-16 unit or code point from an escape, pairing surrogates; a lone surrogate
/// becomes U+FFFD since Rust strings hold only scalar values.
fn push_unit(text: &mut String, pending_high: &mut Option<u32>, unit: u32) {
    if (0xDC00..=0xDFFF).contains(&unit)
        && let Some(high) = pending_high.take()
    {
        let code = 0x10000 + ((high - 0xD800) << 10) + (unit - 0xDC00);
        text.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
        return;
    }
    flush_surrogate(text, pending_high);
    if (0xD800..=0xDBFF).contains(&unit) {
        *pending_high = Some(unit);
    } else {
        text.push(char::from_u32(unit).unwrap_or('\u{FFFD}'));
    }
}

fn flush_surrogate(text: &mut String, pending_high: &mut Option<u32>) {
    if pending_high.take().is_some() {
        text.push('\u{FFFD}');
    }
}

pub(super) fn lex(source: &str) -> Result<Lexed, Diagnostic> {
    let mut lexer = Lexer {
        source,
        chars: source.chars().collect(),
        pos: 0,
        byte: 0,
        unit: 0,
        line: 1,
        line_start: 0,
        line_starts: vec![0],
        tokens: Vec::new(),
        strings: Vec::new(),
    };
    lexer.run()?;
    Ok(Lexed {
        tokens: lexer.tokens,
        strings: lexer.strings,
        line_starts: lexer.line_starts,
    })
}
