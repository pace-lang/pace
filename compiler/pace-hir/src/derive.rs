use crate::hir::*;
use crate::lowering::LoweringContext;
use pace_ast::{BinaryOp, Ident, Type};
use pace_span::{Span, Symbol, intern};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeriveKind {
    Eq,
    ToString,
    Json,
}

impl LoweringContext {
    pub(crate) fn expand_derives(&mut self, declarations: &mut Vec<Decl>) -> Result<(), String> {
        let mut extra_decls: Vec<Decl> = Vec::new();

        // Track methods already defined manually in extensions on target type names
        // so we skip synthesizing conflicting methods on derived enums.
        let mut ext_methods_by_target: std::collections::HashMap<Symbol, HashSet<Symbol>> =
            std::collections::HashMap::new();
        for decl in declarations.iter() {
            if let Decl::Extension {
                id,
                target_type: Type::Named(target_ident),
                methods,
                ..
            } = decl
            {
                let prefix = format!("__ext_{}_", id.0);
                let set = ext_methods_by_target.entry(target_ident.name).or_default();
                for m in methods {
                    if let Decl::Function { name, .. } = m {
                        let short = name.trim_prefix(&prefix);
                        set.insert(intern(short));
                    }
                }
            }
        }

        // Collect names of structs and enums in this module that derive Json
        // so nested fields can call `.toJson()` / `Type.fromJson(...)`.
        let mut json_types: HashSet<Symbol> = HashSet::new();
        for decl in declarations.iter() {
            match decl {
                Decl::Struct {
                    name, annotations, ..
                }
                | Decl::Enum {
                    name, annotations, ..
                } => {
                    if let Ok(ds) = Self::extract_derives(annotations, name.as_str())
                        && ds.iter().any(|(k, _)| *k == DeriveKind::Json)
                    {
                        json_types.insert(*name);
                    }
                }
                _ => {}
            }
        }

        for decl in declarations.iter_mut() {
            match decl {
                Decl::Struct {
                    name,
                    generic_params,
                    fields,
                    methods,
                    annotations,
                    span,
                    ..
                } => {
                    let derives = Self::extract_derives(annotations, name.as_str())?;
                    if derives.is_empty() {
                        continue;
                    }
                    let struct_prefix = format!("{}_", name.as_str());
                    let existing: HashSet<Symbol> = methods
                        .iter()
                        .filter_map(|m| {
                            if let Decl::Function { name: m_name, .. } = m {
                                Some(intern(m_name.trim_prefix(&struct_prefix)))
                            } else {
                                None
                            }
                        })
                        .collect();
                    let self_ty = Self::make_self_type(*name, generic_params.as_ref(), *span);

                    for (kind, dspan) in derives {
                        match kind {
                            DeriveKind::Eq => {
                                if existing.contains(&intern("equals")) {
                                    continue;
                                }
                                let fn_name = intern(&format!("{}_equals", name.as_str()));
                                let m = self.build_struct_equals(
                                    fn_name,
                                    self_ty.clone(),
                                    fields,
                                    dspan,
                                );
                                methods.push(m);
                            }
                            DeriveKind::ToString => {
                                if existing.contains(&intern("toString")) {
                                    continue;
                                }
                                let fn_name = intern(&format!("{}_toString", name.as_str()));
                                let m = self.build_struct_to_string(
                                    fn_name,
                                    *name,
                                    self_ty.clone(),
                                    fields,
                                    dspan,
                                );
                                methods.push(m);
                            }
                            DeriveKind::Json => {
                                if !existing.contains(&intern("toJson")) {
                                    let fn_name = intern(&format!("{}_toJson", name.as_str()));
                                    let m = self.build_struct_to_json(
                                        fn_name,
                                        self_ty.clone(),
                                        fields,
                                        &json_types,
                                        dspan,
                                    );
                                    methods.push(m);
                                }
                                if !existing.contains(&intern("fromJson")) {
                                    let fn_name = intern(&format!("{}_fromJson", name.as_str()));
                                    let m = self.build_struct_from_json(
                                        fn_name,
                                        *name,
                                        self_ty.clone(),
                                        fields,
                                        &json_types,
                                        dspan,
                                    );
                                    methods.push(m);
                                }
                            }
                        }
                    }
                }
                Decl::Enum {
                    name,
                    generic_params,
                    variants,
                    is_private,
                    annotations,
                    span,
                    ..
                } => {
                    let derives = Self::extract_derives(annotations, name.as_str())?;
                    if derives.is_empty() {
                        continue;
                    }
                    let existing = ext_methods_by_target.get(name);
                    let ext_id = self.generate_id();
                    let self_ty = Self::make_self_type(*name, generic_params.as_ref(), *span);
                    let mut ext_methods = Vec::new();

                    for (kind, dspan) in derives {
                        match kind {
                            DeriveKind::Eq => {
                                if existing.is_some_and(|s| s.contains(&intern("equals"))) {
                                    continue;
                                }
                                let fn_name = intern(&format!("__ext_{}_equals", ext_id.0));
                                let m = self.build_enum_equals(fn_name, self_ty.clone(), dspan);
                                ext_methods.push(m);
                            }
                            DeriveKind::ToString => {
                                if existing.is_some_and(|s| s.contains(&intern("toString"))) {
                                    continue;
                                }
                                let fn_name = intern(&format!("__ext_{}_toString", ext_id.0));
                                let m = self.build_enum_to_string(
                                    fn_name,
                                    *name,
                                    self_ty.clone(),
                                    variants,
                                    dspan,
                                );
                                ext_methods.push(m);
                            }
                            DeriveKind::Json => {
                                if !existing.is_some_and(|s| s.contains(&intern("toJson"))) {
                                    let fn_name = intern(&format!("__ext_{}_toJson", ext_id.0));
                                    let m = self.build_enum_to_json(
                                        fn_name,
                                        self_ty.clone(),
                                        variants,
                                        &json_types,
                                        dspan,
                                    );
                                    ext_methods.push(m);
                                }
                            }
                        }
                    }

                    if !ext_methods.is_empty() {
                        extra_decls.push(Decl::Extension {
                            id: ext_id,
                            name: None,
                            generic_params: generic_params.clone(),
                            target_type: self_ty,
                            with: Vec::new(),
                            methods: ext_methods,
                            is_private: *is_private,
                            annotations: Vec::new(),
                            span: *span,
                        });
                    }
                }
                _ => {}
            }
        }

        declarations.extend(extra_decls);
        Ok(())
    }

    fn extract_derives(
        annotations: &[HirAnnotation],
        type_name: &str,
    ) -> Result<Vec<(DeriveKind, Span)>, String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for annot in annotations {
            if annot.name.as_str() != "derive" {
                continue;
            }
            let Some(args) = &annot.args else {
                return Err(format!(
                    "@derive on '{}' requires at least one trait name (e.g. @derive(Eq, ToString))",
                    type_name
                ));
            };
            if args.is_empty() {
                return Err(format!(
                    "@derive on '{}' requires at least one trait name (e.g. @derive(Eq, ToString))",
                    type_name
                ));
            }
            for arg in args {
                let Expr::Ident(_, sym, _, span) = &arg.expr else {
                    return Err(format!(
                        "@derive on '{}' expects trait identifiers (e.g. Eq, ToString)",
                        type_name
                    ));
                };
                let kind = match sym.as_str() {
                    "Eq" => DeriveKind::Eq,
                    "ToString" => DeriveKind::ToString,
                    "Json" => DeriveKind::Json,
                    other => {
                        return Err(format!(
                            "Unknown derive '{}' on '{}'; supported derives: Eq, Json, ToString",
                            other, type_name
                        ));
                    }
                };
                if seen.insert(sym.as_str()) {
                    out.push((kind, *span));
                }
            }
        }
        Ok(out)
    }

    fn make_self_type(name: Symbol, generic_params: Option<&GenericParams>, span: Span) -> Type {
        let base = Type::Named(Ident { name, span });
        if let Some(gps) = generic_params
            && !gps.is_empty()
        {
            let args = gps
                .iter()
                .map(|(p_name, _, _)| {
                    Type::Named(Ident {
                        name: *p_name,
                        span,
                    })
                })
                .collect();
            Type::Generic(Box::new(base), args, span)
        } else {
            base
        }
    }

    fn build_struct_equals(
        &mut self,
        fn_name: Symbol,
        self_ty: Type,
        fields: &[HirFieldDef],
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let other_id = self.generate_id();
        let self_sym = intern("self");
        let other_sym = if fields.is_empty() {
            intern("_other")
        } else {
            intern("other")
        };

        let expr = if fields.is_empty() {
            Expr::BoolLiteral(true, span)
        } else {
            let mut iter = fields.iter().map(|f| Expr::Binary {
                left: Box::new(Expr::MemberAccess {
                    object: Box::new(Expr::Ident(self_id, self_sym, None, span)),
                    member: f.name,
                    span,
                }),
                op: BinaryOp::EqEq,
                right: Box::new(Expr::MemberAccess {
                    object: Box::new(Expr::Ident(other_id, other_sym, None, span)),
                    member: f.name,
                    span,
                }),
                span,
            });
            if let Some(first) = iter.next() {
                iter.fold(first, |acc, rhs| Expr::Binary {
                    left: Box::new(acc),
                    op: BinaryOp::And,
                    right: Box::new(rhs),
                    span,
                })
            } else {
                Expr::BoolLiteral(true, span)
            }
        };

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![
                (self_id, self_sym, self_ty.clone()),
                (other_id, other_sym, self_ty),
            ],
            param_defaults: vec![None, None],
            return_type: Some(Type::Named(Ident {
                name: intern("bool"),
                span,
            })),
            body: Block {
                statements: vec![Stmt::Return(Some(expr), span)],
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn build_struct_to_string(
        &mut self,
        fn_name: Symbol,
        struct_name: Symbol,
        self_ty: Type,
        fields: &[HirFieldDef],
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let self_sym = intern("self");

        let ret_expr = if fields.is_empty() {
            Expr::StringLiteral(format!("\"{}()\"", struct_name.as_str()), span)
        } else {
            let mut parts = Vec::with_capacity(fields.len() * 2 + 1);
            for (i, f) in fields.iter().enumerate() {
                let prefix = if i == 0 {
                    format!("\"{}({}: \"", struct_name.as_str(), f.name.as_str())
                } else {
                    format!("\", {}: \"", f.name.as_str())
                };
                parts.push(Expr::StringLiteral(prefix, span));
                parts.push(Expr::MemberAccess {
                    object: Box::new(Expr::Ident(self_id, self_sym, None, span)),
                    member: f.name,
                    span,
                });
            }
            parts.push(Expr::StringLiteral("\")\"".to_string(), span));
            Expr::InterpolatedString(parts, span)
        };

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![(self_id, self_sym, self_ty)],
            param_defaults: vec![None],
            return_type: Some(Type::Named(Ident {
                name: intern("string"),
                span,
            })),
            body: Block {
                statements: vec![Stmt::Return(Some(ret_expr), span)],
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn build_enum_equals(&mut self, fn_name: Symbol, self_ty: Type, span: Span) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let other_id = self.generate_id();
        let self_sym = intern("self");
        let other_sym = intern("other");

        let expr = Expr::Binary {
            left: Box::new(Expr::Ident(self_id, self_sym, None, span)),
            op: BinaryOp::EqEq,
            right: Box::new(Expr::Ident(other_id, other_sym, None, span)),
            span,
        };

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![
                (self_id, self_sym, self_ty.clone()),
                (other_id, other_sym, self_ty),
            ],
            param_defaults: vec![None, None],
            return_type: Some(Type::Named(Ident {
                name: intern("bool"),
                span,
            })),
            body: Block {
                statements: vec![Stmt::Return(Some(expr), span)],
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn build_enum_to_string(
        &mut self,
        fn_name: Symbol,
        _enum_name: Symbol,
        self_ty: Type,
        variants: &[EnumVariant],
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let self_sym = intern("self");

        let mut arms = Vec::with_capacity(variants.len());
        for v in variants {
            let (pattern, body_expr) = match &v.fields {
                None => (
                    Pattern::Variant {
                        name: v.name,
                        fields: None,
                        span,
                    },
                    Expr::StringLiteral(format!("\"{}\"", v.name.as_str()), span),
                ),
                Some(fields) if fields.is_empty() => (
                    Pattern::Variant {
                        name: v.name,
                        fields: Some(Vec::new()),
                        span,
                    },
                    Expr::StringLiteral(format!("\"{}()\"", v.name.as_str()), span),
                ),
                Some(fields) => {
                    let mut pat_fields = Vec::with_capacity(fields.len());
                    let mut parts = Vec::with_capacity(fields.len() * 2 + 1);
                    for (i, (fname, _)) in fields.iter().enumerate() {
                        let fid = self.generate_id();
                        pat_fields.push((fid, *fname, span));
                        let prefix = if i == 0 {
                            format!("\"{}({}: \"", v.name.as_str(), fname.as_str())
                        } else {
                            format!("\", {}: \"", fname.as_str())
                        };
                        parts.push(Expr::StringLiteral(prefix, span));
                        parts.push(Expr::Ident(fid, *fname, None, span));
                    }
                    parts.push(Expr::StringLiteral("\")\"".to_string(), span));
                    (
                        Pattern::Variant {
                            name: v.name,
                            fields: Some(pat_fields),
                            span,
                        },
                        Expr::InterpolatedString(parts, span),
                    )
                }
            };
            arms.push(MatchArm {
                pattern,
                guard: None,
                body: MatchBody::Expr(Box::new(body_expr)),
                span,
            });
        }

        let match_expr = Expr::Match {
            subject: Box::new(Expr::Ident(self_id, self_sym, None, span)),
            arms,
            span,
        };

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![(self_id, self_sym, self_ty)],
            param_defaults: vec![None],
            return_type: Some(Type::Named(Ident {
                name: intern("string"),
                span,
            })),
            body: Block {
                statements: vec![Stmt::Return(Some(match_expr), span)],
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn json_field_meta(field: &HirFieldDef) -> Result<(bool, String), String> {
        let mut skip = false;
        let mut key = field.name.as_str().to_string();
        for annot in &field.annotations {
            if annot.name.as_str() != "json" {
                continue;
            }
            if let Some(args) = &annot.args {
                for arg in args {
                    match arg.label.map(|l| l.as_str()) {
                        Some("rename") => {
                            if let Expr::StringLiteral(raw, _) = &arg.expr {
                                key = raw.trim_matches('"').to_string();
                            } else {
                                return Err(format!(
                                    "@json(rename: ...) on field '{}' requires a string literal",
                                    field.name.as_str()
                                ));
                            }
                        }
                        None => {
                            if let Expr::Ident(_, sym, _, _) = &arg.expr
                                && sym.as_str() == "skip"
                            {
                                skip = true;
                            } else {
                                return Err(format!(
                                    "Unsupported @json argument on field '{}'; supported: skip, rename: \"...\"",
                                    field.name.as_str()
                                ));
                            }
                        }
                        Some(other) => {
                            return Err(format!(
                                "Unsupported @json option '{}' on field '{}'; supported: skip, rename",
                                other,
                                field.name.as_str()
                            ));
                        }
                    }
                }
            }
        }
        Ok((skip, key))
    }

    fn make_any_type(span: Span) -> Type {
        Type::Named(Ident {
            name: intern("Any"),
            span,
        })
    }

    fn make_map_string_any_type(span: Span) -> Type {
        Type::Generic(
            Box::new(Type::Named(Ident {
                name: intern("Map"),
                span,
            })),
            vec![
                Type::Named(Ident {
                    name: intern("string"),
                    span,
                }),
                Self::make_any_type(span),
            ],
            span,
        )
    }

    fn unique_span(&mut self) -> Span {
        let id = self.generate_id();
        Span::new(pace_span::FileId(u32::MAX), id.0, id.0)
    }

    fn make_to_json_value_expr(
        &mut self,
        val_expr: Expr,
        ty: &Type,
        json_types: &HashSet<Symbol>,
        span: Span,
    ) -> Expr {
        if let Type::Named(id) = ty
            && json_types.contains(&id.name)
        {
            let mspan = self.unique_span();
            Expr::Call {
                callee: Box::new(Expr::MemberAccess {
                    object: Box::new(val_expr),
                    member: intern("toJson"),
                    span: mspan,
                }),
                args: Vec::new(),
                span,
            }
        } else {
            val_expr
        }
    }

    fn build_struct_to_json(
        &mut self,
        fn_name: Symbol,
        self_ty: Type,
        fields: &[HirFieldDef],
        json_types: &HashSet<Symbol>,
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let self_sym = intern("self");
        let obj_id = self.generate_id();
        let obj_sym = intern("__obj");

        let mut stmts = Vec::new();
        stmts.push(Stmt::Let {
            id: obj_id,
            name: obj_sym,
            ty: Some(Self::make_map_string_any_type(span)),
            value: Some(Expr::MapLiteral(Vec::new(), span)),
            span,
        });

        for f in fields {
            let (skip, key) =
                Self::json_field_meta(f).unwrap_or((false, f.name.as_str().to_string()));
            if skip {
                continue;
            }
            let field_access = Expr::MemberAccess {
                object: Box::new(Expr::Ident(self_id, self_sym, None, span)),
                member: f.name,
                span,
            };
            let val_expr = self.make_to_json_value_expr(field_access, &f.ty, json_types, span);
            let assign = Expr::Assign {
                target: Box::new(Expr::Index {
                    target: Box::new(Expr::Ident(obj_id, obj_sym, None, span)),
                    index: Box::new(Expr::StringLiteral(format!("\"{}\"", key), span)),
                    span,
                }),
                value: Box::new(val_expr),
                span,
            };
            stmts.push(Stmt::ExprStmt(assign, span));
        }

        stmts.push(Stmt::Return(
            Some(Expr::Ident(obj_id, obj_sym, None, span)),
            span,
        ));

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![(self_id, self_sym, self_ty)],
            param_defaults: vec![None],
            return_type: Some(Self::make_any_type(span)),
            body: Block {
                statements: stmts,
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn build_struct_from_json(
        &mut self,
        fn_name: Symbol,
        struct_name: Symbol,
        self_ty: Type,
        fields: &[HirFieldDef],
        json_types: &HashSet<Symbol>,
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let raw_id = self.generate_id();
        let raw_sym = intern("raw");
        let obj_id = self.generate_id();
        let obj_sym = intern("__obj");

        let make_err = |msg: String, _err_id: HirId| -> Expr {
            Expr::BuiltinCall(
                intern("error"),
                vec![Expr::StringLiteral(format!("\"{}\"", msg), span)],
                span,
            )
        };

        let mut stmts = Vec::new();
        let err_obj_id = self.generate_id();
        let obj_cast_span = self.unique_span();
        stmts.push(Stmt::Let {
            id: obj_id,
            name: obj_sym,
            ty: None,
            value: Some(Expr::Catch {
                expr: Box::new(Expr::AsOpt {
                    expr: Box::new(Expr::Ident(raw_id, raw_sym, None, span)),
                    ty: Self::make_map_string_any_type(span),
                    span: obj_cast_span,
                }),
                err_binding: None,
                body: CatchBody::Block(Block {
                    statements: vec![Stmt::Return(
                        Some(make_err(
                            format!("Expected JSON object for {}", struct_name.as_str()),
                            err_obj_id,
                        )),
                        span,
                    )],
                    span,
                }),
                span,
            }),
            span,
        });

        let mut ctor_args = Vec::new();
        for f in fields {
            let (skip, key) =
                Self::json_field_meta(f).unwrap_or((false, f.name.as_str().to_string()));
            if skip {
                continue;
            }
            let local_id = self.generate_id();
            let raw_lookup = Expr::Index {
                target: Box::new(Expr::Ident(obj_id, obj_sym, None, span)),
                index: Box::new(Expr::StringLiteral(format!("\"{}\"", key), span)),
                span,
            };

            let value_expr = if let Type::Optional(inner, _) = &f.ty {
                // Optional field: allow missing or null, otherwise cast to inner type.
                let opt_raw_id = self.generate_id();
                let opt_raw_sym = intern(&format!("__raw_{}", f.name.as_str()));
                stmts.push(Stmt::Let {
                    id: opt_raw_id,
                    name: opt_raw_sym,
                    ty: None,
                    value: Some(raw_lookup),
                    span,
                });
                let null_cond = Expr::Binary {
                    left: Box::new(Expr::Ident(opt_raw_id, opt_raw_sym, None, span)),
                    op: BinaryOp::EqEq,
                    right: Box::new(Expr::Null(span)),
                    span,
                };
                let opt_cast_span = self.unique_span();
                let non_null_expr = Expr::AsOpt {
                    expr: Box::new(Expr::Ident(opt_raw_id, opt_raw_sym, None, span)),
                    ty: (**inner).clone(),
                    span: opt_cast_span,
                };
                Expr::If {
                    cond: Box::new(null_cond),
                    then_block: Block {
                        statements: vec![Stmt::ExprStmt(Expr::Null(span), span)],
                        span,
                    },
                    else_block: Some(Block {
                        statements: vec![Stmt::ExprStmt(non_null_expr, span)],
                        span,
                    }),
                    span,
                }
            } else if let Type::Named(tid) = &f.ty
                && json_types.contains(&tid.name)
            {
                let nested_raw_id = self.generate_id();
                let nested_raw_sym = intern(&format!("__raw_{}", f.name.as_str()));
                let err_id = self.generate_id();
                stmts.push(Stmt::Let {
                    id: nested_raw_id,
                    name: nested_raw_sym,
                    ty: None,
                    value: Some(Expr::Catch {
                        expr: Box::new(raw_lookup),
                        err_binding: None,
                        body: CatchBody::Block(Block {
                            statements: vec![Stmt::Return(
                                Some(make_err(
                                    format!("Missing field '{}' on {}", key, struct_name.as_str()),
                                    err_id,
                                )),
                                span,
                            )],
                            span,
                        }),
                        span,
                    }),
                    span,
                });
                let type_ident_id = self.generate_id();
                let mspan = self.unique_span();
                Expr::Try(
                    Box::new(Expr::Call {
                        callee: Box::new(Expr::MemberAccess {
                            object: Box::new(Expr::Ident(type_ident_id, tid.name, None, span)),
                            member: intern("fromJson"),
                            span: mspan,
                        }),
                        args: vec![HirCallArg {
                            label: None,
                            expr: Expr::Ident(nested_raw_id, nested_raw_sym, None, span),
                        }],
                        span,
                    }),
                    span,
                )
            } else {
                let err_id = self.generate_id();
                let raw_f_id = self.generate_id();
                let raw_f_sym = intern(&format!("__raw_{}", f.name.as_str()));
                stmts.push(Stmt::Let {
                    id: raw_f_id,
                    name: raw_f_sym,
                    ty: None,
                    value: Some(Expr::Catch {
                        expr: Box::new(raw_lookup),
                        err_binding: None,
                        body: CatchBody::Block(Block {
                            statements: vec![Stmt::Return(
                                Some(make_err(
                                    format!("Missing field '{}' on {}", key, struct_name.as_str()),
                                    err_id,
                                )),
                                span,
                            )],
                            span,
                        }),
                        span,
                    }),
                    span,
                });
                let err_cast_id = self.generate_id();
                let cast_span = self.unique_span();
                Expr::Catch {
                    expr: Box::new(Expr::AsOpt {
                        expr: Box::new(Expr::Ident(raw_f_id, raw_f_sym, None, span)),
                        ty: f.ty.clone(),
                        span: cast_span,
                    }),
                    err_binding: None,
                    body: CatchBody::Block(Block {
                        statements: vec![Stmt::Return(
                            Some(make_err(
                                format!("Invalid field '{}' on {}", key, struct_name.as_str()),
                                err_cast_id,
                            )),
                            span,
                        )],
                        span,
                    }),
                    span,
                }
            };

            stmts.push(Stmt::Let {
                id: local_id,
                name: f.name,
                ty: Some(f.ty.clone()),
                value: Some(value_expr),
                span,
            });
            ctor_args.push(HirCallArg {
                label: Some(f.name),
                expr: Expr::Ident(local_id, f.name, None, span),
            });
        }

        let ctor_type_id = self.generate_id();
        let ctor_call = Expr::Call {
            callee: Box::new(Expr::Ident(ctor_type_id, struct_name, None, span)),
            args: ctor_args,
            span,
        };
        stmts.push(Stmt::Return(
            Some(Expr::BuiltinCall(intern("ok"), vec![ctor_call], span)),
            span,
        ));

        let ret_ty = Type::Generic(
            Box::new(Type::Named(Ident {
                name: intern("Result"),
                span,
            })),
            vec![
                self_ty,
                Type::Named(Ident {
                    name: intern("string"),
                    span,
                }),
            ],
            span,
        );

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![(raw_id, raw_sym, Self::make_any_type(span))],
            param_defaults: vec![None],
            return_type: Some(ret_ty),
            body: Block {
                statements: stmts,
                span,
            },
            is_static: true,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }

    fn build_enum_to_json(
        &mut self,
        fn_name: Symbol,
        self_ty: Type,
        variants: &[EnumVariant],
        json_types: &HashSet<Symbol>,
        span: Span,
    ) -> Decl {
        let fn_id = self.generate_id();
        let self_id = self.generate_id();
        let self_sym = intern("self");

        let mut arms = Vec::with_capacity(variants.len());
        for v in variants {
            let (pattern, body_expr) = match &v.fields {
                None => (
                    Pattern::Variant {
                        name: v.name,
                        fields: None,
                        span,
                    },
                    Expr::StringLiteral(format!("\"{}\"", v.name.as_str()), span),
                ),
                Some(fields) if fields.is_empty() => (
                    Pattern::Variant {
                        name: v.name,
                        fields: Some(Vec::new()),
                        span,
                    },
                    Expr::StringLiteral(format!("\"{}\"", v.name.as_str()), span),
                ),
                Some(fields) => {
                    let mut pat_fields = Vec::with_capacity(fields.len());
                    let mut payload_pairs = Vec::with_capacity(fields.len());
                    for (fname, fty) in fields {
                        let fid = self.generate_id();
                        pat_fields.push((fid, *fname, span));
                        let val_expr = self.make_to_json_value_expr(
                            Expr::Ident(fid, *fname, None, span),
                            fty,
                            json_types,
                            span,
                        );
                        payload_pairs.push((
                            Expr::StringLiteral(format!("\"{}\"", fname.as_str()), span),
                            val_expr,
                        ));
                    }
                    let outer = Expr::MapLiteral(
                        vec![(
                            Expr::StringLiteral(format!("\"{}\"", v.name.as_str()), span),
                            Expr::MapLiteral(payload_pairs, span),
                        )],
                        span,
                    );
                    (
                        Pattern::Variant {
                            name: v.name,
                            fields: Some(pat_fields),
                            span,
                        },
                        outer,
                    )
                }
            };
            arms.push(MatchArm {
                pattern,
                guard: None,
                body: MatchBody::Expr(Box::new(body_expr)),
                span,
            });
        }

        let match_expr = Expr::Match {
            subject: Box::new(Expr::Ident(self_id, self_sym, None, span)),
            arms,
            span,
        };

        Decl::Function {
            id: fn_id,
            name: fn_name,
            generic_params: None,
            params: vec![(self_id, self_sym, self_ty)],
            param_defaults: vec![None],
            return_type: Some(Self::make_any_type(span)),
            body: Block {
                statements: vec![Stmt::Return(Some(match_expr), span)],
                span,
            },
            is_static: false,
            is_private: false,
            is_async: false,
            is_extern: false,
            is_unsafe: false,
            annotations: Vec::new(),
            span,
        }
    }
}
