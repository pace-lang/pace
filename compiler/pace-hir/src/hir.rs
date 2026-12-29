use pace_ast::{BinaryOp, Type};
use pace_span::{Span, Symbol};

#[derive(Debug, Clone, PartialEq)]
pub struct HirAnnotation {
    pub name: Symbol,
    pub args: Option<Vec<HirCallArg>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirFieldDef {
    pub name: Symbol,
    pub ty: Type,
    pub default_value: Option<Expr>,
    pub is_mut: bool,
    pub is_private: bool,
    pub annotations: Vec<HirAnnotation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirStaticFieldDef {
    pub name: Symbol,
    pub ty: Type,
    pub value: Expr,
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirConstFieldDef {
    pub name: Symbol,
    pub ty: Type,
    pub value: Expr,
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirCallArg {
    pub label: Option<Symbol>,
    pub expr: Expr,
}

/// A unique ID for variables and definitions across the entire program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HirId(pub u32);

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub statements: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        id: HirId,
        name: Symbol,
        ty: Option<Type>,
        value: Option<Expr>,
        span: Span,
    },
    Var {
        id: HirId,
        name: Symbol,
        ty: Option<Type>,
        value: Option<Expr>,
        span: Span,
    },
    ExprStmt(Expr, Span),
    Return(Option<Expr>, Span),
    Break(Span),
    Continue(Span),
    Defer(Block, Span),
}

use pace_span::FileId;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub modules: BTreeMap<Symbol, Module>,
    pub module_order: Vec<Symbol>,
    pub name_spans: HashMap<HirId, pace_span::Span>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: Symbol,
    pub file_id: FileId,
    pub declarations: Vec<Decl>,
}

impl Program {
    pub fn resolve_traits(&mut self, reporter: &mut pace_errors::Reporter) {
        let mut max_id = 0u32;
        for module in self.modules.values() {
            for decl in &module.declarations {
                max_id = max_id.max(Self::decl_max_id(decl));
            }
        }
        let mut next_id = max_id.saturating_add(10_000);
        let mut trait_methods = std::collections::HashMap::new();

        for module in self.modules.values() {
            for decl in &module.declarations {
                if let Decl::Trait { name, methods, .. } = decl {
                    trait_methods.insert(*name, methods.clone());
                }
            }
        }

        for module in self.modules.values_mut() {
            for decl in &mut module.declarations {
                if let Decl::Struct {
                    name,
                    with,
                    methods,
                    span,
                    ..
                }
                | Decl::Class {
                    name,
                    with,
                    methods,
                    span,
                    ..
                }
                | Decl::Actor {
                    name,
                    with,
                    methods,
                    span,
                    ..
                } = decl
                {
                    for trait_name in with {
                        if let Some(t_methods) = trait_methods.get(trait_name) {
                            for t_method in t_methods {
                                if let Decl::Function {
                                    name: t_m_name,
                                    body,
                                    ..
                                } = t_method
                                {
                                    // Extract actual method name (remove trait prefix)
                                    let trait_prefix = format!("{}_", trait_name);
                                    let actual_name = t_m_name.trim_prefix(&trait_prefix);

                                    // Check if class already has this method
                                    let class_prefix = format!("{}_", name);
                                    let has_method = methods.iter().any(|m| {
                                        if let Decl::Function { name: m_name, .. } = m {
                                            m_name.trim_prefix(&class_prefix) == actual_name
                                        } else {
                                            false
                                        }
                                    });

                                    if !has_method {
                                        if body.statements.is_empty() {
                                            reporter.report(pace_errors::Diagnostic::error(format!("Class/Struct '{}' must implement required method '{}' from Trait '{}'", name, actual_name, trait_name))
                                            .with_span(*span));
                                        } else {
                                            let struct_name = *name;
                                            // Clone and inject default method with fresh HirIds
                                            let mut new_method = t_method.clone();
                                            if let Decl::Function {
                                                ref mut name,
                                                ref mut params,
                                                ..
                                            } = new_method
                                            {
                                                *name = pace_span::intern(&format!(
                                                    "{}_{}",
                                                    struct_name, actual_name
                                                ));
                                                if !params.is_empty() && params[0].1 == "self" {
                                                    params[0].2 =
                                                        pace_ast::Type::Named(pace_ast::Ident {
                                                            name: struct_name,
                                                            span: *span,
                                                        });
                                                }
                                            }
                                            Self::remap_decl_ids(
                                                &mut new_method,
                                                &mut next_id,
                                                &mut self.name_spans,
                                            );
                                            methods.push(new_method);
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if let Decl::Extension {
                    id: ext_id,
                    name: ext_name,
                    target_type,
                    with,
                    methods,
                    span,
                    ..
                } = decl
                {
                    let ext_prefix = format!("__ext_{}_", ext_id.0);
                    for trait_name in with {
                        if let Some(t_methods) = trait_methods.get(trait_name) {
                            for t_method in t_methods {
                                if let Decl::Function {
                                    name: t_m_name,
                                    body,
                                    ..
                                } = t_method
                                {
                                    let trait_prefix = format!("{}_", trait_name);
                                    let actual_name = t_m_name.trim_prefix(&trait_prefix);
                                    let has_method = methods.iter().any(|m| {
                                        if let Decl::Function { name: m_name, .. } = m {
                                            m_name.trim_prefix(&ext_prefix) == actual_name
                                        } else {
                                            false
                                        }
                                    });
                                    if !has_method {
                                        if body.statements.is_empty() {
                                            let label = ext_name
                                                .map(|s| format!("Extension '{}'", s))
                                                .unwrap_or_else(|| "Extension".to_string());
                                            reporter.report(
                                                pace_errors::Diagnostic::error(format!(
                                                    "{} must implement required method '{}' from Trait '{}'",
                                                    label, actual_name, trait_name
                                                ))
                                                .with_span(*span),
                                            );
                                        } else {
                                            let mut new_method = t_method.clone();
                                            if let Decl::Function {
                                                ref mut name,
                                                ref mut params,
                                                ..
                                            } = new_method
                                            {
                                                *name = pace_span::intern(&format!(
                                                    "{}{}",
                                                    ext_prefix, actual_name
                                                ));
                                                if !params.is_empty() && params[0].1 == "self" {
                                                    params[0].2 = target_type.clone();
                                                }
                                            }
                                            Self::remap_decl_ids(
                                                &mut new_method,
                                                &mut next_id,
                                                &mut self.name_spans,
                                            );
                                            methods.push(new_method);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn decl_max_id(decl: &Decl) -> u32 {
        match decl {
            Decl::Let { id, .. }
            | Decl::Var { id, .. }
            | Decl::Const { id, .. }
            | Decl::ExternConst { id, .. }
            | Decl::Enum { id, .. }
            | Decl::TypeAlias { id, .. } => id.0,
            Decl::Function { id, params, .. } => {
                params.iter().fold(id.0, |acc, (pid, _, _)| acc.max(pid.0))
            }
            Decl::Struct { id, methods, .. }
            | Decl::Class { id, methods, .. }
            | Decl::Actor { id, methods, .. }
            | Decl::Trait { id, methods, .. }
            | Decl::Extension { id, methods, .. } => methods
                .iter()
                .fold(id.0, |acc, m| acc.max(Self::decl_max_id(m))),
            _ => 0,
        }
    }

    fn remap_decl_ids(
        decl: &mut Decl,
        next_id: &mut u32,
        name_spans: &mut std::collections::HashMap<HirId, Span>,
    ) {
        let mut id_map = std::collections::HashMap::new();
        if let Decl::Function {
            id, params, body, ..
        } = decl
        {
            let new_fn_id = HirId(*next_id);
            *next_id += 1;
            id_map.insert(*id, new_fn_id);
            *id = new_fn_id;

            for (pid, _, _) in params.iter_mut() {
                let new_pid = HirId(*next_id);
                *next_id += 1;
                id_map.insert(*pid, new_pid);
                *pid = new_pid;
            }

            Self::remap_block_ids(body, &mut id_map, next_id);
        }
        for (old_id, new_id) in id_map {
            if let Some(span) = name_spans.get(&old_id).copied() {
                name_spans.insert(new_id, span);
            }
        }
    }

    fn remap_block_ids(
        block: &mut Block,
        id_map: &mut std::collections::HashMap<HirId, HirId>,
        next_id: &mut u32,
    ) {
        for stmt in &mut block.statements {
            Self::remap_stmt_ids(stmt, id_map, next_id);
        }
    }

    fn remap_stmt_ids(
        stmt: &mut Stmt,
        id_map: &mut std::collections::HashMap<HirId, HirId>,
        next_id: &mut u32,
    ) {
        match stmt {
            Stmt::Let { id, value, .. } | Stmt::Var { id, value, .. } => {
                if let Some(val) = value {
                    Self::remap_expr_ids(val, id_map, next_id);
                }
                let new_id = HirId(*next_id);
                *next_id += 1;
                id_map.insert(*id, new_id);
                *id = new_id;
            }
            Stmt::Return(Some(expr), _) | Stmt::ExprStmt(expr, _) => {
                Self::remap_expr_ids(expr, id_map, next_id);
            }
            Stmt::Return(None, _) | Stmt::Break(_) | Stmt::Continue(_) => {}
            Stmt::Defer(block, _) => {
                Self::remap_block_ids(block, id_map, next_id);
            }
        }
    }

    fn remap_expr_ids(
        expr: &mut Expr,
        id_map: &mut std::collections::HashMap<HirId, HirId>,
        next_id: &mut u32,
    ) {
        match expr {
            Expr::Ident(id, ..) => {
                if let Some(&mapped) = id_map.get(id) {
                    *id = mapped;
                }
            }
            Expr::Binary { left, right, .. } => {
                Self::remap_expr_ids(left, id_map, next_id);
                Self::remap_expr_ids(right, id_map, next_id);
            }
            Expr::Unary { expr, .. }
            | Expr::Await(expr, _)
            | Expr::Try(expr, _)
            | Expr::ForceUnwrap(expr, _)
            | Expr::Is { expr, .. }
            | Expr::AsOpt { expr, .. } => {
                Self::remap_expr_ids(expr, id_map, next_id);
            }
            Expr::Catch {
                expr,
                err_binding,
                body,
                ..
            } => {
                Self::remap_expr_ids(expr, id_map, next_id);
                if let Some((err_id, _, _)) = err_binding {
                    let new_id = HirId(*next_id);
                    *next_id += 1;
                    id_map.insert(*err_id, new_id);
                    *err_id = new_id;
                }
                match body {
                    CatchBody::Expr(e) => Self::remap_expr_ids(e, id_map, next_id),
                    CatchBody::Block(b) => Self::remap_block_ids(b, id_map, next_id),
                }
            }
            Expr::Assign { target, value, .. } | Expr::CompoundAssign { target, value, .. } => {
                Self::remap_expr_ids(target, id_map, next_id);
                Self::remap_expr_ids(value, id_map, next_id);
            }
            Expr::Call { callee, args, .. } => {
                Self::remap_expr_ids(callee, id_map, next_id);
                for arg in args {
                    Self::remap_expr_ids(&mut arg.expr, id_map, next_id);
                }
            }
            Expr::BuiltinCall(_, args, _) => {
                for arg in args {
                    Self::remap_expr_ids(arg, id_map, next_id);
                }
            }
            Expr::MemberAccess { object, .. } | Expr::OptionalMemberAccess { object, .. } => {
                Self::remap_expr_ids(object, id_map, next_id);
            }
            Expr::Index { target, index, .. } | Expr::OptionalIndex { target, index, .. } => {
                Self::remap_expr_ids(target, id_map, next_id);
                Self::remap_expr_ids(index, id_map, next_id);
            }
            Expr::ListLiteral(items, _)
            | Expr::SetLiteral(items, _)
            | Expr::Tuple(items, _)
            | Expr::InterpolatedString(items, _) => {
                for item in items {
                    Self::remap_expr_ids(item, id_map, next_id);
                }
            }
            Expr::MapLiteral(entries, _) => {
                for (k, v) in entries {
                    Self::remap_expr_ids(k, id_map, next_id);
                    Self::remap_expr_ids(v, id_map, next_id);
                }
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                Self::remap_expr_ids(cond, id_map, next_id);
                Self::remap_block_ids(then_block, id_map, next_id);
                if let Some(eb) = else_block {
                    Self::remap_block_ids(eb, id_map, next_id);
                }
            }
            Expr::While { cond, body, .. } => {
                Self::remap_expr_ids(cond, id_map, next_id);
                Self::remap_block_ids(body, id_map, next_id);
            }
            Expr::Unsafe { block, .. } => {
                Self::remap_block_ids(block, id_map, next_id);
            }
            Expr::Match { subject, arms, .. } => {
                Self::remap_expr_ids(subject, id_map, next_id);
                for arm in arms {
                    Self::remap_pattern_ids(&mut arm.pattern, id_map, next_id);
                    if let Some(g) = &mut arm.guard {
                        Self::remap_expr_ids(g, id_map, next_id);
                    }
                    match &mut arm.body {
                        MatchBody::Expr(e) => Self::remap_expr_ids(e, id_map, next_id),
                        MatchBody::Block(b) => Self::remap_block_ids(b, id_map, next_id),
                    }
                }
            }
            Expr::Closure {
                params,
                body,
                captured_vars,
                ..
            } => {
                for p in params.iter_mut() {
                    let new_pid = HirId(*next_id);
                    *next_id += 1;
                    id_map.insert(p.id, new_pid);
                    p.id = new_pid;
                }
                for cap in captured_vars.iter_mut() {
                    if let Some(&mapped) = id_map.get(cap) {
                        *cap = mapped;
                    }
                }
                match body {
                    ClosureBody::Expr(e) => Self::remap_expr_ids(e, id_map, next_id),
                    ClosureBody::Block(b) => Self::remap_block_ids(b, id_map, next_id),
                }
            }
            _ => {}
        }
    }

    fn remap_pattern_ids(
        pattern: &mut Pattern,
        id_map: &mut std::collections::HashMap<HirId, HirId>,
        next_id: &mut u32,
    ) {
        match pattern {
            Pattern::Ident(id, _, _) => {
                let new_id = HirId(*next_id);
                *next_id += 1;
                id_map.insert(*id, new_id);
                *id = new_id;
            }
            Pattern::Variant {
                fields: Some(fs), ..
            } => {
                for (id, _, _) in fs {
                    let new_id = HirId(*next_id);
                    *next_id += 1;
                    id_map.insert(*id, new_id);
                    *id = new_id;
                }
            }
            Pattern::Or(pats, _) => {
                for p in pats {
                    Self::remap_pattern_ids(p, id_map, next_id);
                }
            }
            Pattern::Tuple(pats, _) => {
                for p in pats {
                    Self::remap_pattern_ids(p, id_map, next_id);
                }
            }
            Pattern::Variant { fields: None, .. }
            | Pattern::Range { .. }
            | Pattern::IntLiteral(_, _)
            | Pattern::BoolLiteral(_, _)
            | Pattern::StringLiteral(_, _)
            | Pattern::Null(_)
            | Pattern::CatchAll(_) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirImportItem {
    pub name: Symbol,
    pub alias: Option<Symbol>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImportFilter {
    Named(Vec<HirImportItem>),
    Wildcard,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Decl {
    Import {
        path: Vec<Symbol>,
        alias: Option<Symbol>,
        filter: Option<ImportFilter>,
        is_export: bool,
        span: Span,
    },
    Let {
        id: HirId,
        name: Symbol,
        ty: Option<Type>,
        value: Option<Expr>,
        is_private: bool,
        span: Span,
    },
    Var {
        id: HirId,
        name: Symbol,
        ty: Option<Type>,
        value: Option<Expr>,
        is_private: bool,
        span: Span,
    },
    Const {
        id: HirId,
        name: Symbol,
        ty: Option<Type>,
        value: Expr,
        is_private: bool,
        span: Span,
    },
    Struct {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        with: Vec<Symbol>,
        fields: Vec<HirFieldDef>,
        static_fields: Vec<HirStaticFieldDef>,
        const_fields: Vec<HirConstFieldDef>,
        methods: Vec<Decl>, // Lowered to global functions anyway, but kept for namespacing if needed
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Class {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        with: Vec<Symbol>,
        fields: Vec<HirFieldDef>,
        static_fields: Vec<HirStaticFieldDef>,
        const_fields: Vec<HirConstFieldDef>,
        methods: Vec<Decl>,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Actor {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        with: Vec<Symbol>,
        fields: Vec<HirFieldDef>,
        methods: Vec<Decl>,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Trait {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        methods: Vec<Decl>,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Extension {
        id: HirId,
        name: Option<Symbol>,
        generic_params: Option<GenericParams>,
        target_type: Type,
        with: Vec<Symbol>,
        methods: Vec<Decl>,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Enum {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        variants: Vec<EnumVariant>,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    TypeAlias {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        ty: Type,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Function {
        id: HirId,
        name: Symbol,
        generic_params: Option<GenericParams>,
        params: Vec<(HirId, Symbol, Type)>,
        param_defaults: Vec<Option<Expr>>,
        return_type: Option<Type>,
        body: Block,
        is_static: bool,
        is_private: bool,
        is_async: bool,
        is_extern: bool,
        is_unsafe: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    ExternConst {
        id: HirId,
        name: Symbol,
        ty: Type,
        is_private: bool,
        annotations: Vec<HirAnnotation>,
        span: Span,
    },
    Expr(Expr, Span),
}

impl Decl {
    pub fn annotations(&self) -> &[HirAnnotation] {
        match self {
            Decl::Struct { annotations, .. }
            | Decl::Class { annotations, .. }
            | Decl::Actor { annotations, .. }
            | Decl::Trait { annotations, .. }
            | Decl::Extension { annotations, .. }
            | Decl::Enum { annotations, .. }
            | Decl::TypeAlias { annotations, .. }
            | Decl::Function { annotations, .. }
            | Decl::ExternConst { annotations, .. } => annotations,
            _ => &[],
        }
    }

    pub fn has_annotation(&self, name: &str) -> bool {
        self.annotations().iter().any(|a| a.name.as_str() == name)
    }

    pub fn get_annotation(&self, name: &str) -> Option<&HirAnnotation> {
        self.annotations().iter().find(|a| a.name.as_str() == name)
    }

    pub fn span(&self) -> Span {
        match self {
            Decl::Import { span, .. }
            | Decl::Let { span, .. }
            | Decl::Var { span, .. }
            | Decl::Const { span, .. }
            | Decl::Struct { span, .. }
            | Decl::Class { span, .. }
            | Decl::Actor { span, .. }
            | Decl::Trait { span, .. }
            | Decl::Extension { span, .. }
            | Decl::Enum { span, .. }
            | Decl::TypeAlias { span, .. }
            | Decl::Function { span, .. }
            | Decl::ExternConst { span, .. }
            | Decl::Expr(_, span) => *span,
        }
    }
}

pub type GenericParams = Vec<(Symbol, Vec<Type>, Option<Type>)>;

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: Symbol,
    pub id: HirId,
    pub fields: Option<Vec<(Symbol, Type)>>,
    pub annotations: Vec<HirAnnotation>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    IntLiteral(String, Span),
    FloatLiteral(String, Span),
    BoolLiteral(bool, Span),
    StringLiteral(String, Span),
    BytesLiteral(Vec<u8>, Span),
    InterpolatedString(Vec<Expr>, Span),
    Null(Span),
    Ident(HirId, Symbol, Option<Vec<Type>>, Span),
    Binary {
        left: Box<Expr>,
        op: BinaryOp,
        right: Box<Expr>,
        span: Span,
    },
    MemberAccess {
        object: Box<Expr>,
        member: Symbol,
        span: Span,
    },
    OptionalMemberAccess {
        object: Box<Expr>,
        member: Symbol,
        span: Span,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<HirCallArg>,
        span: Span,
    },
    BuiltinCall(Symbol, Vec<Expr>, Span),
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
        op: pace_ast::BinaryOp,
        value: Box<Expr>,
        span: Span,
    },
    Match {
        subject: Box<Expr>,
        arms: Vec<MatchArm>,
        span: Span,
    },
    Closure {
        params: Vec<HirClosureParam>,
        return_type: Option<Type>,
        body: ClosureBody,
        captured_vars: Vec<HirId>,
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
        err_binding: Option<(HirId, Symbol, Span)>,
        body: CatchBody,
        span: Span,
    },
    ListLiteral(Vec<Expr>, Span),
    MapLiteral(Vec<(Expr, Expr)>, Span),
    SetLiteral(Vec<Expr>, Span),
    Tuple(Vec<Expr>, Span),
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
        op: pace_ast::UnaryOp,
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
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ClosureBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirClosureParam {
    pub id: HirId,
    pub name: Symbol,
    pub ty: Option<Type>,
    pub span: Span,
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
    Ident(HirId, Symbol, Span),
    Variant {
        name: Symbol,
        fields: Option<Vec<(HirId, Symbol, Span)>>,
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

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::IntLiteral(_, span) => *span,
            Expr::FloatLiteral(_, span) => *span,
            Expr::BoolLiteral(_, span) => *span,
            Expr::Null(span) => *span,
            Expr::StringLiteral(_, span) => *span,
            Expr::BytesLiteral(_, span) => *span,
            Expr::InterpolatedString(_, span) => *span,
            Expr::Ident(_, _, _, span) => *span,
            Expr::Binary { span, .. } => *span,
            Expr::MemberAccess { span, .. } => *span,
            Expr::OptionalMemberAccess { span, .. } => *span,
            Expr::Call { span, .. } => *span,
            Expr::BuiltinCall(_, _, span) => *span,
            Expr::If { span, .. } => *span,
            Expr::While { span, .. } => *span,
            Expr::Assign { span, .. } => *span,
            Expr::CompoundAssign { span, .. } => *span,
            Expr::Match { span, .. } => *span,
            Expr::Closure { span, .. } => *span,
            Expr::Await(_, span) => *span,
            Expr::Try(_, span) => *span,
            Expr::ForceUnwrap(_, span) => *span,
            Expr::Is { span, .. } | Expr::AsOpt { span, .. } => *span,
            Expr::Catch { span, .. } => *span,
            Expr::ListLiteral(_, span) => *span,
            Expr::MapLiteral(_, span) => *span,
            Expr::SetLiteral(_, span) => *span,
            Expr::Tuple(_, span) => *span,
            Expr::Index { span, .. } => *span,
            Expr::OptionalIndex { span, .. } => *span,
            Expr::Unary { span, .. } => *span,
            Expr::Unsafe { span, .. } => *span,
        }
    }
}
