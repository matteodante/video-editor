//! The syntax tree a [`super::Program`] keeps. It owns plain data only (`Box`, `Vec`, `String`),
//! so a compiled program is `Send + Sync`. The resolver fills every identifier's [`Res`] and every
//! scope's slot numbers once, so evaluation never looks a name up.

/// A UTF-16 range in the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn to(self, other: Span) -> Span {
        Span {
            start: self.start,
            end: other.end.max(self.start),
        }
    }
}

#[derive(Debug)]
pub(super) struct Script {
    pub body: Vec<Stmt>,
    pub scope: Scope,
    pub num_slots: u32,
    /// UTF-16 offset of the first unit of every line, for line and column of a runtime error.
    pub line_starts: Vec<u32>,
}

/// The bindings a block, function body or loop head creates on entry: `let`/`const` slots go
/// back to "uninitialized", hoisted function declarations get their closures.
#[derive(Debug, Default)]
pub(super) struct Scope {
    pub lexical: Vec<u32>,
    pub functions: Vec<FnDecl>,
}

#[derive(Debug)]
pub(super) struct FnDecl {
    pub name: String,
    pub span: Span,
    pub slot: u32,
    pub def: FunctionDef,
}

#[derive(Debug)]
pub(super) struct FunctionDef {
    pub name: Option<String>,
    pub params: Vec<Binding>,
    pub body: FnBody,
    pub scope: Scope,
    pub num_slots: u32,
    /// A named function expression sees itself under its name in this slot.
    pub self_slot: Option<u32>,
    pub span: Span,
}

#[derive(Debug)]
pub(super) enum FnBody {
    Block(Vec<Stmt>),
    /// An arrow function's expression body.
    Expr(Box<Node>),
}

/// A declared name and the frame slot the resolver gave it.
#[derive(Debug)]
pub(super) struct Binding {
    pub name: String,
    pub span: Span,
    pub slot: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeclKind {
    Var,
    Let,
    Const,
}

#[derive(Debug)]
pub(super) struct Declarator {
    pub target: Binding,
    pub init: Option<Node>,
}

/// A statement. The large variants are boxed so a `Stmt` stays small: parsing, resolving and
/// running nested statements recurse, and small values keep those stack frames small.
#[derive(Debug)]
pub(super) enum Stmt {
    Expr(Node),
    Decl(DeclKind, Vec<Declarator>),
    If {
        branches: Vec<(Node, Stmt)>,
        otherwise: Option<Box<Stmt>>,
    },
    For {
        span: Span,
        scope: Box<Scope>,
        init: Option<Box<Stmt>>,
        test: Option<Box<Node>>,
        update: Option<Box<Node>>,
        body: Box<Stmt>,
    },
    ForOf {
        span: Span,
        scope: Box<Scope>,
        target: Box<ForTarget>,
        iterable: Box<Node>,
        body: Box<Stmt>,
    },
    While {
        span: Span,
        test: Box<Node>,
        body: Box<Stmt>,
    },
    DoWhile {
        span: Span,
        body: Box<Stmt>,
        test: Box<Node>,
    },
    Break,
    Continue,
    Return(Option<Box<Node>>, Span),
    Throw(Box<Node>, Span),
    Switch {
        scope: Box<Scope>,
        discriminant: Box<Node>,
        cases: Vec<Case>,
    },
    Try {
        block: Box<Block>,
        catch: Option<Box<Catch>>,
        finally: Option<Box<Block>>,
    },
    Block(Box<Block>),
    Empty,
}

#[derive(Debug)]
pub(super) enum ForTarget {
    Decl(DeclKind, Binding),
    Place(Node),
}

#[derive(Debug)]
pub(super) struct Case {
    pub test: Option<Node>,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub(super) struct Catch {
    pub param: Option<Binding>,
    pub block: Block,
}

#[derive(Debug)]
pub(super) struct Block {
    pub scope: Scope,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub(super) struct Node {
    pub kind: Expr,
    pub span: Span,
}

#[derive(Debug)]
pub(super) enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Null,
    Ident(Ident),
    /// `None` is a hole (`[1, , 2]`).
    Array(Vec<Option<Node>>),
    Object(Vec<(String, Node)>),
    Function(Box<FunctionDef>),
    Unary(UnaryOp, Box<Node>),
    Update {
        increment: bool,
        prefix: bool,
        target: Box<Node>,
    },
    /// A left-associative run of operators of one precedence (`a - b - c`), kept flat so a long
    /// sum is not a deep tree.
    Binary(Box<Node>, Vec<(BinaryOp, Node)>),
    Logical(Box<Node>, Vec<(LogicalOp, Node)>),
    Conditional(Box<Node>, Box<Node>, Box<Node>),
    Assign {
        op: Option<BinaryOp>,
        target: Box<Node>,
        value: Box<Node>,
    },
    Member {
        object: Box<Node>,
        name: String,
        atom: Option<Atom>,
    },
    Index {
        object: Box<Node>,
        index: Box<Node>,
    },
    Call {
        callee: Box<Node>,
        args: Vec<Node>,
    },
    /// The comma operator: every item in order, the last one's value.
    Sequence(Vec<Node>),
}

#[derive(Debug)]
pub(super) struct Ident {
    pub name: String,
    pub res: Res,
}

/// What an identifier names, filled by the resolver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Res {
    Pending,
    /// A slot `depth` function frames up from the current one.
    Local {
        depth: u16,
        slot: u32,
        mode: Mode,
        binding: u32,
    },
    Global(Global),
}

/// How a slot was declared: what reading it before initialization and assigning it do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// `var`, parameters, catch parameters, function declarations.
    Var,
    Let,
    Const,
    /// Assigned without a declaration: a top-level variable, "not defined" until assigned.
    Implicit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum UnaryOp {
    Not,
    Neg,
    Plus,
    BitNot,
    TypeOf,
    Void,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    UShr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LogicalOp {
    And,
    Or,
    Nullish,
}

/// A name the runtime knows without a binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Global {
    Value,
    Time,
    ThisProperty,
    ThisLayer,
    ThisComp,
    ColorDepth,
    NaN,
    Infinity,
    Undefined,
    Ns(Ns),
    Fn(Builtin),
    /// A member of `thisLayer` used bare (`position`, `effect(...)`, `index`).
    LayerMember(Atom),
    /// A member of `thisProperty` used bare (`wiggle(...)`, `loopOut()`, `numKeys`).
    PropMember(Atom),
    /// `Date`, `eval` and the like: a ReferenceError when read.
    Forbidden,
    /// The composition frame (`time` in frames), kept from the first expression language so saved
    /// projects keep evaluating.
    Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ns {
    Math,
    Array,
    Object,
}

/// A function value the runtime provides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Builtin {
    Number,
    String,
    Boolean,
    Error,
    ParseInt,
    ParseFloat,
    IsNaN,
    IsFinite,
    IsArray,
    Keys,
    Comp,
    Layer,
    Prop,
    Linear,
    Ease,
    EaseIn,
    EaseOut,
    Add,
    Sub,
    Mul,
    Div,
    Clamp,
    Dot,
    Cross,
    Normalize,
    Length,
    LookAt,
    SeedRandom,
    Random,
    GaussRandom,
    Noise,
    PosterizeTime,
    TimeToFrames,
    FramesToTime,
    TimeToSeconds,
    DegreesToRadians,
    RadiansToDegrees,
    RgbToHsl,
    HslToRgb,
    HexToRgb,
    Math(MathFn),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MathFn {
    Abs,
    Acos,
    Asin,
    Atan,
    Atan2,
    Ceil,
    Cos,
    Exp,
    Floor,
    Log,
    Log10,
    Log2,
    Max,
    Min,
    Pow,
    Round,
    Sign,
    Sin,
    Sqrt,
    Tan,
    Trunc,
    Hypot,
    Cbrt,
}

/// Names that are always unavailable, with the error they give.
pub(super) const FORBIDDEN: &[&str] = &[
    "Date",
    "eval",
    "Function",
    "require",
    "setTimeout",
    "setInterval",
];

/// Resolves a free identifier: the language's globals first, then After Effects' own, then the
/// members of `thisLayer` and `thisProperty` that After Effects lets an expression use bare.
pub(super) fn global(name: &str) -> Option<Global> {
    use Builtin as B;
    let g = match name {
        "value" | "preValue" => Global::Value,
        "time" => Global::Time,
        "frame" => Global::Frame,
        "thisProperty" => Global::ThisProperty,
        "thisLayer" => Global::ThisLayer,
        "thisComp" => Global::ThisComp,
        "colorDepth" => Global::ColorDepth,
        "NaN" => Global::NaN,
        "Infinity" => Global::Infinity,
        "undefined" => Global::Undefined,
        "Math" => Global::Ns(Ns::Math),
        "Array" => Global::Ns(Ns::Array),
        "Object" => Global::Ns(Ns::Object),
        "Number" => Global::Fn(B::Number),
        "String" => Global::Fn(B::String),
        "Boolean" => Global::Fn(B::Boolean),
        "Error" => Global::Fn(B::Error),
        "parseInt" => Global::Fn(B::ParseInt),
        "parseFloat" => Global::Fn(B::ParseFloat),
        "isNaN" => Global::Fn(B::IsNaN),
        "isFinite" => Global::Fn(B::IsFinite),
        "comp" => Global::Fn(B::Comp),
        "layer" => Global::Fn(B::Layer),
        "prop" => Global::Fn(B::Prop),
        "linear" => Global::Fn(B::Linear),
        "ease" => Global::Fn(B::Ease),
        "easeIn" => Global::Fn(B::EaseIn),
        "easeOut" => Global::Fn(B::EaseOut),
        "add" => Global::Fn(B::Add),
        "sub" => Global::Fn(B::Sub),
        "mul" => Global::Fn(B::Mul),
        "div" => Global::Fn(B::Div),
        "clamp" => Global::Fn(B::Clamp),
        "dot" => Global::Fn(B::Dot),
        "cross" => Global::Fn(B::Cross),
        "normalize" => Global::Fn(B::Normalize),
        "length" => Global::Fn(B::Length),
        "lookAt" => Global::Fn(B::LookAt),
        "seedRandom" => Global::Fn(B::SeedRandom),
        "random" => Global::Fn(B::Random),
        "gaussRandom" => Global::Fn(B::GaussRandom),
        "noise" => Global::Fn(B::Noise),
        "posterizeTime" => Global::Fn(B::PosterizeTime),
        "timeToFrames" => Global::Fn(B::TimeToFrames),
        "framesToTime" => Global::Fn(B::FramesToTime),
        "timeToSeconds" => Global::Fn(B::TimeToSeconds),
        "degreesToRadians" => Global::Fn(B::DegreesToRadians),
        "radiansToDegrees" => Global::Fn(B::RadiansToDegrees),
        "rgbToHsl" => Global::Fn(B::RgbToHsl),
        "hslToRgb" => Global::Fn(B::HslToRgb),
        "hexToRgb" => Global::Fn(B::HexToRgb),
        _ if FORBIDDEN.contains(&name) => Global::Forbidden,
        _ => {
            let atom = Atom::from_name(name)?;
            if atom.is_layer_member() {
                Global::LayerMember(atom)
            } else if atom.is_property_member() {
                Global::PropMember(atom)
            } else {
                return None;
            }
        }
    };
    Some(g)
}

macro_rules! atoms {
    ($($variant:ident = $name:literal,)*) => {
        /// A member name the runtime dispatches on, interned at compile time.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Atom {
            $($variant,)*
        }

        impl Atom {
            pub fn from_name(name: &str) -> Option<Atom> {
                match name {
                    $($name => Some(Atom::$variant),)*
                    _ => None,
                }
            }

            pub fn name(self) -> &'static str {
                match self {
                    $(Atom::$variant => $name,)*
                }
            }
        }
    };
}

atoms! {
    Length = "length",
    ToString = "toString",
    ToFixed = "toFixed",
    ToUpperCase = "toUpperCase",
    ToLowerCase = "toLowerCase",
    Substr = "substr",
    Substring = "substring",
    Slice = "slice",
    Split = "split",
    IndexOf = "indexOf",
    LastIndexOf = "lastIndexOf",
    Replace = "replace",
    Trim = "trim",
    CharAt = "charAt",
    CharCodeAt = "charCodeAt",
    PadStart = "padStart",
    PadEnd = "padEnd",
    Repeat = "repeat",
    StartsWith = "startsWith",
    EndsWith = "endsWith",
    Includes = "includes",
    Concat = "concat",
    Push = "push",
    Pop = "pop",
    Shift = "shift",
    Unshift = "unshift",
    Join = "join",
    Reverse = "reverse",
    Map = "map",
    Filter = "filter",
    ForEach = "forEach",
    Reduce = "reduce",
    SomeOf = "some",
    Every = "every",
    Find = "find",
    FindIndex = "findIndex",
    Sort = "sort",
    Abs = "abs",
    Acos = "acos",
    Asin = "asin",
    Atan = "atan",
    Atan2 = "atan2",
    Ceil = "ceil",
    Cos = "cos",
    Exp = "exp",
    Floor = "floor",
    Log = "log",
    Log10 = "log10",
    Log2 = "log2",
    Max = "max",
    Min = "min",
    Pow = "pow",
    Round = "round",
    Sign = "sign",
    Sin = "sin",
    Sqrt = "sqrt",
    Tan = "tan",
    Trunc = "trunc",
    Hypot = "hypot",
    Cbrt = "cbrt",
    Random = "random",
    Pi = "PI",
    E = "E",
    Ln2 = "LN2",
    Ln10 = "LN10",
    Log2e = "LOG2E",
    Log10e = "LOG10E",
    Sqrt2 = "SQRT2",
    Sqrt1_2 = "SQRT1_2",
    IsArray = "isArray",
    Keys = "keys",
    Name = "name",
    Index = "index",
    InPoint = "inPoint",
    OutPoint = "outPoint",
    StartTime = "startTime",
    Width = "width",
    Height = "height",
    Parent = "parent",
    HasParent = "hasParent",
    Transform = "transform",
    Position = "position",
    AnchorPoint = "anchorPoint",
    Scale = "scale",
    Rotation = "rotation",
    Opacity = "opacity",
    Text = "text",
    Effect = "effect",
    SourceRectAtTime = "sourceRectAtTime",
    ToComp = "toComp",
    FromComp = "fromComp",
    ToWorld = "toWorld",
    FromWorld = "fromWorld",
    Property = "property",
    XPosition = "xPosition",
    YPosition = "yPosition",
    ZPosition = "zPosition",
    XRotation = "xRotation",
    YRotation = "yRotation",
    ZRotation = "zRotation",
    Orientation = "orientation",
    SourceText = "sourceText",
    Layer = "layer",
    Duration = "duration",
    FrameDuration = "frameDuration",
    NumLayers = "numLayers",
    Value = "value",
    ValueAtTime = "valueAtTime",
    VelocityAtTime = "velocityAtTime",
    SpeedAtTime = "speedAtTime",
    Velocity = "velocity",
    Speed = "speed",
    NumKeys = "numKeys",
    Key = "key",
    NearestKey = "nearestKey",
    Wiggle = "wiggle",
    LoopOut = "loopOut",
    LoopIn = "loopIn",
    LoopOutDuration = "loopOutDuration",
    LoopInDuration = "loopInDuration",
    Smooth = "smooth",
    Param = "param",
    NumProperties = "numProperties",
}

impl Atom {
    /// Members of a layer that After Effects also exposes as bare globals.
    pub fn is_layer_member(self) -> bool {
        use Atom::*;
        matches!(
            self,
            Name | Index
                | InPoint
                | OutPoint
                | StartTime
                | Width
                | Height
                | Parent
                | HasParent
                | Transform
                | Position
                | AnchorPoint
                | Scale
                | Rotation
                | Opacity
                | Text
                | Effect
                | SourceRectAtTime
                | ToComp
                | FromComp
                | ToWorld
                | FromWorld
        )
    }

    /// Members of a property that After Effects also exposes as bare globals.
    pub fn is_property_member(self) -> bool {
        use Atom::*;
        matches!(
            self,
            ValueAtTime
                | VelocityAtTime
                | SpeedAtTime
                | Velocity
                | Speed
                | NumKeys
                | Key
                | NearestKey
                | Wiggle
                | LoopOut
                | LoopIn
                | LoopOutDuration
                | LoopInDuration
                | Smooth
        )
    }
}
