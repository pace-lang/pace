use pace_span::{FileId, Span, Symbol};

#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub name: Ident,
    pub args: Option<Vec<CallArg>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldDef {
    pub name: Ident,
    pub ty: Type,
    pub default_value: Option<Expr>,
    pub is_mut: bool,
    pub is_private: bool,
    pub annotations: Vec<Annotation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaticFieldDef {
    pub name: Ident,
    pub ty: Type,
    pub value: Expr,
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConstFieldDef {
    pub name: Ident,
    pub ty: Type,
    pub value: Expr,
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallArg {
    pub label: Option<Ident>,
    pub expr: Expr,
}

use std::collections::BTreeMap;

/// Represents a complete parsed Pace program consisting of multiple modules.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub modules: BTreeMap<Symbol, Module>,
    pub module_order: Vec<Symbol>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: Symbol,
    pub file_id: FileId,
    pub declarations: Vec<Decl>,
    pub comments: Vec<(Span, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ident {
    pub name: Symbol,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GenericParam {
    pub name: Ident,
    pub trait_bounds: Vec<Type>,
    pub default: Option<Type>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportItem {
    pub name: Ident,
    pub alias: Option<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImportFilter {
    Named(Vec<ImportItem>),
    Wildcard(Span),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    Import {
        path: Vec<Ident>,
        alias: Option<Ident>,
        filter: Option<ImportFilter>,
        is_export: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Let {
        name: Ident,
        ty: Option<Type>,
        value: Option<Expr>,
        is_private: bool,
        span: Span,
    },
    Var {
        name: Ident,
        ty: Option<Type>,
        value: Option<Expr>,
        is_private: bool,
        span: Span,
    },
    Const {
        name: Ident,
        ty: Option<Type>,
        value: Expr,
        is_private: bool,
        span: Span,
    },
    ExternConst {
        name: Ident,
        ty: Type,
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    ExternBlock {
        abi: Option<String>,
        items: Vec<Decl>,
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Function {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        params: Vec<(Ident, Type)>,
        param_defaults: Vec<Option<Expr>>,
        return_type: Option<Type>,
        body: Block,
        is_static: bool,
        is_private: bool,
        is_async: bool,
        is_extern: bool,
        is_unsafe: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Struct {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        with: Vec<Ident>,
        fields: Vec<FieldDef>, // name, type, default, is_optional, is_private
        static_fields: Vec<StaticFieldDef>, // name, type, default, is_private
        const_fields: Vec<ConstFieldDef>,
        methods: Vec<Decl>, // Expects Decl::Function
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Class {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        with: Vec<Ident>,
        fields: Vec<FieldDef>,
        static_fields: Vec<StaticFieldDef>,
        const_fields: Vec<ConstFieldDef>,
        methods: Vec<Decl>, // Expects Decl::Function
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Actor {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        with: Vec<Ident>,
        fields: Vec<FieldDef>,
        methods: Vec<Decl>, // Expects Decl::Function
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Trait {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        methods: Vec<Decl>, // Expects Decl::Function
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Extension {
        name: Option<Ident>,
        generic_params: Option<Vec<GenericParam>>,
        target_type: Type,
        with: Vec<Ident>,
        methods: Vec<Decl>, // Expects Decl::Function
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Enum {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        variants: Vec<EnumVariant>,
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    TypeAlias {
        name: Ident,
        generic_params: Option<Vec<GenericParam>>,
        ty: Type,
        is_private: bool,
        annotations: Vec<Annotation>,
        span: Span,
    },
    Expr(Expr, Span),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: Ident,
    pub fields: Option<Vec<(Ident, Type)>>,
    pub annotations: Vec<Annotation>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    Named(Ident),
    Generic(Box<Type>, Vec<Type>, Span),
    Optional(Box<Type>, Span),
    Closure(Vec<Type>, Box<Type>, Span),
    Tuple(Vec<Type>, Span),
    Array(Box<Type>, usize, Span),
    DynTrait(Box<Type>, Span),
}

impl Type {
    pub fn span(&self) -> Span {
        match self {
            Type::Named(ident) => ident.span,
            Type::Generic(_, _, span) => *span,
            Type::Optional(_, span) => *span,
            Type::Closure(_, _, span) => *span,
            Type::Tuple(_, span) => *span,
            Type::Array(_, _, span) => *span,
            Type::DynTrait(_, span) => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub statements: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DestructureTarget {
    Ident(Ident),
    Tuple(Vec<DestructureTarget>, Span),
}

impl DestructureTarget {
    pub fn span(&self) -> Span {
        match self {
            DestructureTarget::Ident(id) => id.span,
            DestructureTarget::Tuple(_, span) => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        name: Ident,
        ty: Option<Type>,
        value: Option<Expr>,
        span: Span,
    },
    Var {
        name: Ident,
        ty: Option<Type>,
        value: Option<Expr>,
        span: Span,
    },
    TupleDestructure {
        targets: Vec<DestructureTarget>,
        is_mut: bool,
        value: Expr,
        span: Span,
    },
    ExprStmt(Expr, Span),
    Return(Option<Expr>, Span),
    Break(Span),
    Continue(Span),
    Defer(Block, Span),
    For {
        var: Ident,
        iter: Expr,
        body: Block,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    IntLiteral(String, Span),
    FloatLiteral(String, Span),
    StringLiteral(String, Span),
    InterpolatedString(Vec<Expr>, Span),
    Null(Span),
    Ident(Ident, Option<Vec<Type>>),
    Binary {
        left: Box<Expr>,
        op: BinaryOp,
        right: Box<Expr>,
        span: Span,
    },
    MemberAccess {
        object: Box<Expr>,
        member: Ident,
        span: Span,
    },
    OptionalMemberAccess {
        object: Box<Expr>,
        member: Ident,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<CallArg>,
        span: Span,
    },
    If {
        cond: Box<Expr>,
        then_block: Block,
        else_block: Option<Block>,
        span: Span,
    },
    While {
        cond: Box<Expr>,
        body: Block,
        span: Span,
    },
    Assign {
        target: Box<Expr>,
        value: Box<Expr>,
        span: Span,
    },
    CompoundAssign {
        target: Box<Expr>,
        op: BinaryOp,
        value: Box<Expr>,
        span: Span,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
        span: Span,
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Closure {
        params: Vec<ClosureParam>,
        return_type: Option<Type>,
        body: ClosureBody,
        span: Span,
    },
    Await(Box<Expr>, Span),
    Try(Box<Expr>, Span),
    ForceUnwrap(Box<Expr>, Span),
    Is {
        expr: Box<Expr>,
        ty: Type,
        span: Span,
    },
    AsOpt {
        expr: Box<Expr>,
        ty: Type,
        span: Span,
    },
    Catch {
        expr: Box<Expr>,
        err_binding: Option<Ident>,
        body: CatchBody,
        span: Span,
    },
    ListLiteral(Vec<Expr>, Span),
    Tuple(Vec<Expr>, Span),
    MapLiteral(Vec<(Expr, Expr)>, Span),
    SetLiteral(Vec<Expr>, Span),
    Index {
        target: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    OptionalIndex {
        target: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Unsafe {
        block: Block,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CatchBody {
    Block(Block),
    Expr(Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClosureBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClosureParam {
    pub name: Ident,
    pub ty: Option<Type>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: MatchBody,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Ident(Ident),
    Variant {
        name: Ident,
        fields: Option<Vec<Ident>>,
        span: Span,
    },
    Tuple(Vec<Pattern>, Span),
    Range {
        start: String,
        end: String,
        inclusive: bool,
        span: Span,
    },
    IntLiteral(String, Span),
    BoolLiteral(bool, Span),
    StringLiteral(String, Span),
    Null(Span),
    Or(Vec<Pattern>, Span),
    CatchAll(Span),
}

impl Pattern {
    pub fn span(&self) -> Span {
        match self {
            Pattern::Ident(id) => id.span,
            Pattern::Variant { span, .. }
            | Pattern::Tuple(_, span)
            | Pattern::Range { span, .. }
            | Pattern::IntLiteral(_, span)
            | Pattern::BoolLiteral(_, span)
            | Pattern::StringLiteral(_, span)
            | Pattern::Null(span)
            | Pattern::Or(_, span)
            | Pattern::CatchAll(span) => *span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    EqEq,
    NotEq,
    Gt,
    Lt,
    GtEq,
    LtEq,
    NullCoalesce,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::IntLiteral(_, span) => *span,
            Expr::FloatLiteral(_, span) => *span,
            Expr::StringLiteral(_, span) => *span,
            Expr::InterpolatedString(_, span) => *span,
            Expr::Null(span) => *span,
            Expr::Ident(ident, type_args) => {
                if let Some(args) = type_args
                    && let Some(last) = args.last()
                {
                    return ident.span.merge(last.span());
                }
                ident.span
            }
            Expr::Binary { span, .. } => *span,
            Expr::MemberAccess { span, .. } => *span,
            Expr::OptionalMemberAccess { span, .. } => *span,
            Expr::Call { span, .. } => *span,
            Expr::If { span, .. } => *span,
            Expr::While { span, .. } => *span,
            Expr::Assign { span, .. } => *span,
            Expr::CompoundAssign { span, .. } => *span,
            Expr::Range { span, .. } => *span,
            Expr::Match { span, .. } => *span,
            Expr::Closure { span, .. } => *span,
            Expr::Await(_, span) => *span,
            Expr::Try(_, span) => *span,
            Expr::ForceUnwrap(_, span) => *span,
            Expr::Is { span, .. } | Expr::AsOpt { span, .. } => *span,
            Expr::Catch { span, .. } => *span,
            Expr::ListLiteral(_, span) => *span,
            Expr::Tuple(_, span) => *span,
            Expr::MapLiteral(_, span) => *span,
            Expr::SetLiteral(_, span) => *span,
            Expr::Index { span, .. } => *span,
            Expr::OptionalIndex { span, .. } => *span,
            Expr::Unary { span, .. } => *span,
            Expr::Unsafe { span, .. } => *span,
        }
    }
}

impl Decl {
    pub fn span(&self) -> Span {
        match self {
            Decl::Import { span, .. } => *span,
            Decl::Let { span, .. } => *span,
            Decl::Var { span, .. } => *span,
            Decl::Const { span, .. } => *span,
            Decl::ExternConst { span, .. } => *span,
            Decl::ExternBlock { span, .. } => *span,
            Decl::Function { span, .. } => *span,
            Decl::Struct { span, .. } => *span,
            Decl::Class { span, .. } => *span,
            Decl::Actor { span, .. } => *span,
            Decl::Trait { span, .. } => *span,
            Decl::Extension { span, .. } => *span,
            Decl::Enum { span, .. } => *span,
            Decl::TypeAlias { span, .. } => *span,
            Decl::Expr(_, span) => *span,
        }
    }
}

impl Stmt {
    pub fn span(&self) -> Span {
        match self {
            Stmt::Let { span, .. } => *span,
            Stmt::Var { span, .. } => *span,
            Stmt::ExprStmt(_, span) => *span,
            Stmt::Return(_, span) => *span,
            Stmt::Break(span) | Stmt::Continue(span) | Stmt::Defer(_, span) => *span,
            Stmt::For { span, .. } => *span,
            Stmt::TupleDestructure { span, .. } => *span,
        }
    }
}

impl Ident {
    pub fn span(&self) -> Span {
        self.span
    }
}

impl Annotation {
    pub fn span(&self) -> Span {
        self.span
    }
}

impl FieldDef {
    pub fn span(&self) -> Span {
        let end = self
            .default_value
            .as_ref()
            .map(|e| e.span())
            .unwrap_or_else(|| self.ty.span());
        self.name.span.merge(end)
    }
}

impl StaticFieldDef {
    pub fn span(&self) -> Span {
        self.name.span.merge(self.value.span())
    }
}

impl ConstFieldDef {
    pub fn span(&self) -> Span {
        self.name.span.merge(self.value.span())
    }
}

impl CallArg {
    pub fn span(&self) -> Span {
        match &self.label {
            Some(label) => label.span.merge(self.expr.span()),
            None => self.expr.span(),
        }
    }
}

impl GenericParam {
    pub fn span(&self) -> Span {
        let mut span = self.name.span;
        if let Some(last_bound) = self.trait_bounds.last() {
            span = span.merge(last_bound.span());
        }
        if let Some(default) = &self.default {
            span = span.merge(default.span());
        }
        span
    }
}

impl EnumVariant {
    pub fn span(&self) -> Span {
        self.span
    }
}

impl Block {
    pub fn span(&self) -> Span {
        self.span
    }
}

impl CatchBody {
    pub fn span(&self) -> Span {
        match self {
            CatchBody::Block(b) => b.span,
            CatchBody::Expr(e) => e.span(),
        }
    }
}

impl ClosureBody {
    pub fn span(&self) -> Span {
        match self {
            ClosureBody::Block(b) => b.span,
            ClosureBody::Expr(e) => e.span(),
        }
    }
}

impl ClosureParam {
    pub fn span(&self) -> Span {
        match &self.ty {
            Some(ty) => self.name.span.merge(ty.span()),
            None => self.name.span,
        }
    }
}

impl MatchBody {
    pub fn span(&self) -> Span {
        match self {
            MatchBody::Block(b) => b.span,
            MatchBody::Expr(e) => e.span(),
        }
    }
}

impl MatchArm {
    pub fn span(&self) -> Span {
        self.span
    }
}
