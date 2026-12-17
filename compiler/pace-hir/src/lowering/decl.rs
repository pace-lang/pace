use crate::hir::*;
use pace_ast as ast;

use super::LoweringContext;

impl LoweringContext {
    pub(crate) fn lower_annotations(
        &mut self,
        annots: Vec<ast::Annotation>,
    ) -> Result<Vec<HirAnnotation>, String> {
        let mut out = Vec::with_capacity(annots.len());
        for a in annots {
            let args = match a.args {
                Some(list) => {
                    let mut lowered_args = Vec::with_capacity(list.len());
                    for arg in list {
                        lowered_args.push(HirCallArg {
                            label: arg.label.map(|l| l.name),
                            expr: self.lower_expr(arg.expr)?,
                        });
                    }
                    Some(lowered_args)
                }
                None => None,
            };
            out.push(HirAnnotation {
                name: a.name.name,
                args,
                span: a.span,
            });
        }
        Ok(out)
    }

    pub(crate) fn lower_decl(&mut self, decl: ast::Decl) -> Result<Option<Decl>, String> {
        match decl {
            ast::Decl::Import {
                path,
                alias,
                filter,
                is_export,
                span,
            } => Ok(Some(Decl::Import {
                path: path.into_iter().map(|i| i.name).collect(),
                alias: alias.map(|i| i.name),
                filter: filter.map(|f| match f {
                    ast::ImportFilter::Named(items) => ImportFilter::Named(
                        items
                            .into_iter()
                            .map(|item| HirImportItem {
                                name: item.name.name,
                                alias: item.alias.map(|a| a.name),
                                span: item.span,
                            })
                            .collect(),
                    ),
                    ast::ImportFilter::Wildcard(_) => ImportFilter::Wildcard,
                }),
                is_export,
                span,
            })),
            ast::Decl::Let {
                name,
                ty,
                value,
                is_private,
                span,
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                self.name_spans.insert(id, name.span);
                let lowered_value = match value {
                    Some(expr) => Some(self.lower_expr(expr)?),
                    None => None,
                };
                Ok(Some(Decl::Let {
                    id,
                    name: name.name,
                    ty,
                    value: lowered_value,
                    is_private,
                    span,
                }))
            }
            ast::Decl::Var {
                name,
                ty,
                value,
                is_private,
                span,
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                self.name_spans.insert(id, name.span);
                let lowered_value = match value {
                    Some(expr) => Some(self.lower_expr(expr)?),
                    None => None,
                };
                Ok(Some(Decl::Var {
                    id,
                    name: name.name,
                    ty,
                    value: lowered_value,
                    is_private,
                    span,
                }))
            }
            ast::Decl::Const {
                name,
                ty,
                value,
                is_private,
                span,
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                self.name_spans.insert(id, name.span);
                let lowered_value = self.lower_expr(value)?;
                Ok(Some(Decl::Const {
                    id,
                    name: name.name,
                    ty,
                    value: lowered_value,
                    is_private,
                    span,
                }))
            }
            ast::Decl::ExternConst {
                name,
                ty,
                is_private,
                annotations,
                span,
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                self.name_spans.insert(id, name.span);
                Ok(Some(Decl::ExternConst {
                    id,
                    name: name.name,
                    ty,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::ExternBlock { .. } => Ok(None),
            ast::Decl::Struct {
                name,
                generic_params,
                with,
                fields,
                static_fields,
                const_fields,
                methods,
                is_private,
                annotations,
                span,
                ..
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                let mut lowered_fields = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    ty: field_ty,
                    default_value: field_val,
                    is_mut,
                    is_private: is_field_private,
                    annotations: field_annotations,
                } in fields.clone()
                {
                    let lowered_val = match field_val {
                        Some(v) => Some(self.lower_expr(v)?),
                        None => None,
                    };
                    let lowered_annots = self.lower_annotations(field_annotations)?;
                    lowered_fields.push(crate::hir::HirFieldDef {
                        name: field_name.name,
                        ty: field_ty.clone(),
                        default_value: lowered_val,
                        is_mut,
                        is_private: is_field_private,
                        annotations: lowered_annots,
                    });
                }

                let mut lowered_static = Vec::new();
                for pace_ast::StaticFieldDef {
                    name: sf_name,
                    ty: sf_ty,
                    value: sf_val,
                    is_private: is_field_private,
                } in static_fields
                {
                    lowered_static.push(crate::hir::HirStaticFieldDef {
                        name: sf_name.name,
                        ty: sf_ty,
                        value: self.lower_expr(sf_val)?,
                        is_private: is_field_private,
                    });
                }
                let mut lowered_const = Vec::new();
                for pace_ast::ConstFieldDef {
                    name: cf_name,
                    ty: cf_ty,
                    value: cf_val,
                    is_private: is_field_private,
                } in const_fields
                {
                    lowered_const.push(crate::hir::HirConstFieldDef {
                        name: cf_name.name,
                        ty: cf_ty,
                        value: self.lower_expr(cf_val)?,
                        is_private: is_field_private,
                    });
                }

                let mut initializers = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    default_value: field_val,
                    ..
                } in &fields
                {
                    if let Some(val) = field_val {
                        let lhs = ast::Expr::MemberAccess {
                            object: Box::new(ast::Expr::Ident(
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: field_name.span,
                                },
                                None,
                            )),
                            member: *field_name,
                            span: field_name.span,
                        };
                        let stmt = ast::Stmt::ExprStmt(
                            ast::Expr::Assign {
                                target: Box::new(lhs),
                                value: Box::new(val.clone()),
                                span: val.span(),
                            },
                            val.span(),
                        );
                        initializers.push(stmt);
                    }
                }

                let mut methods = methods;
                if !initializers.is_empty() {
                    let mut has_init = false;
                    for method in &mut methods {
                        if let ast::Decl::Function {
                            name: m_name, body, ..
                        } = method
                            && m_name.name == "init"
                        {
                            has_init = true;
                            for (i, init) in initializers.iter().enumerate() {
                                body.statements.insert(i, init.clone());
                            }
                        }
                    }
                    if !has_init {
                        let synthetic_init = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern("init"),
                                span,
                            },
                            generic_params: None,
                            params: vec![],
                            param_defaults: vec![],
                            return_type: None,
                            body: ast::Block {
                                statements: initializers,
                                span,
                            },
                            is_static: false,
                            annotations: vec![],
                            is_private: false,
                            is_async: false,
                            is_extern: false,
                            is_unsafe: false,
                            span,
                        };
                        methods.push(synthetic_init);
                    }
                }

                let mut lowered_methods = Vec::new();
                for method in methods {
                    if let ast::Decl::Function {
                        name: m_name,
                        generic_params: m_generic_params,
                        params,
                        param_defaults,
                        return_type,
                        body,
                        span: m_span,
                        is_static,
                        annotations,
                        is_private: is_method_private,
                        is_async,
                        ..
                    } = method
                    {
                        let mut new_params = Vec::new();
                        let mut new_defaults = Vec::new();
                        if !is_static {
                            new_params.push((
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: m_name.span,
                                },
                                ast::Type::Named(name),
                            ));
                            new_defaults.push(None);
                        }
                        new_params.extend(params);
                        new_defaults.extend(param_defaults);
                        let m_decl = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern(&format!("{}_{}", name.name, m_name.name)),
                                span: m_name.span,
                            },
                            generic_params: m_generic_params,
                            params: new_params,
                            param_defaults: new_defaults,
                            return_type,
                            body,
                            span: m_span,
                            is_static,
                            annotations,
                            is_private: is_method_private,
                            is_async,
                            is_extern: false,
                            is_unsafe: false,
                        };
                        if let Some(lowered) = self.lower_decl(m_decl)? {
                            lowered_methods.push(lowered);
                        }
                    }
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                let hir_with = with.into_iter().map(|w| w.name).collect();
                Ok(Some(Decl::Struct {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    with: hir_with,
                    fields: lowered_fields,
                    static_fields: lowered_static,
                    const_fields: lowered_const,
                    methods: lowered_methods,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::Class {
                name,
                generic_params,
                with,
                fields,
                static_fields,
                const_fields,
                methods,
                is_private,
                annotations,
                span,
                ..
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                let mut lowered_fields = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    ty: field_ty,
                    default_value: field_val,
                    is_mut,
                    is_private: is_field_private,
                    annotations: field_annotations,
                } in fields.clone()
                {
                    let lowered_val = match field_val {
                        Some(v) => Some(self.lower_expr(v)?),
                        None => None,
                    };
                    lowered_fields.push(crate::hir::HirFieldDef {
                        name: field_name.name,
                        ty: field_ty,
                        default_value: lowered_val,
                        is_mut,
                        is_private: is_field_private,
                        annotations: self.lower_annotations(field_annotations)?,
                    });
                }

                let mut lowered_static = Vec::new();
                for pace_ast::StaticFieldDef {
                    name: sf_name,
                    ty: sf_ty,
                    value: sf_val,
                    is_private: is_field_private,
                } in static_fields
                {
                    lowered_static.push(crate::hir::HirStaticFieldDef {
                        name: sf_name.name,
                        ty: sf_ty,
                        value: self.lower_expr(sf_val)?,
                        is_private: is_field_private,
                    });
                }
                let mut lowered_const = Vec::new();
                for pace_ast::ConstFieldDef {
                    name: cf_name,
                    ty: cf_ty,
                    value: cf_val,
                    is_private: is_field_private,
                } in const_fields
                {
                    lowered_const.push(crate::hir::HirConstFieldDef {
                        name: cf_name.name,
                        ty: cf_ty,
                        value: self.lower_expr(cf_val)?,
                        is_private: is_field_private,
                    });
                }

                let mut initializers = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    default_value: field_val,
                    ..
                } in &fields
                {
                    if let Some(val) = field_val {
                        let lhs = ast::Expr::MemberAccess {
                            object: Box::new(ast::Expr::Ident(
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: field_name.span,
                                },
                                None,
                            )),
                            member: *field_name,
                            span: field_name.span,
                        };
                        let stmt = ast::Stmt::ExprStmt(
                            ast::Expr::Assign {
                                target: Box::new(lhs),
                                value: Box::new(val.clone()),
                                span: val.span(),
                            },
                            val.span(),
                        );
                        initializers.push(stmt);
                    }
                }

                let mut methods = methods;
                if !initializers.is_empty() {
                    let mut has_init = false;
                    for method in &mut methods {
                        if let ast::Decl::Function {
                            name: m_name, body, ..
                        } = method
                            && m_name.name == "init"
                        {
                            has_init = true;
                            for (i, init) in initializers.iter().enumerate() {
                                body.statements.insert(i, init.clone());
                            }
                        }
                    }
                    if !has_init {
                        let synthetic_init = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern("init"),
                                span,
                            },
                            generic_params: None,
                            params: vec![],
                            param_defaults: vec![],
                            return_type: None,
                            body: ast::Block {
                                statements: initializers,
                                span,
                            },
                            is_static: false,
                            annotations: vec![],
                            is_private: false,
                            is_async: false,
                            is_extern: false,
                            is_unsafe: false,
                            span,
                        };
                        methods.push(synthetic_init);
                    }
                }

                let mut lowered_methods = Vec::new();
                for method in methods {
                    if let ast::Decl::Function {
                        name: m_name,
                        generic_params: m_generic_params,
                        params,
                        param_defaults,
                        return_type,
                        body,
                        span: m_span,
                        is_static,
                        annotations,
                        is_private: is_method_private,
                        is_async,
                        ..
                    } = method
                    {
                        let mut new_params = Vec::new();
                        let mut new_defaults = Vec::new();
                        if !is_static {
                            new_params.push((
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: m_name.span,
                                },
                                ast::Type::Named(name),
                            ));
                            new_defaults.push(None);
                        }
                        new_params.extend(params);
                        new_defaults.extend(param_defaults);
                        let m_decl = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern(&format!("{}_{}", name.name, m_name.name)),
                                span: m_name.span,
                            },
                            generic_params: m_generic_params,
                            params: new_params,
                            param_defaults: new_defaults,
                            return_type,
                            body,
                            span: m_span,
                            is_static,
                            annotations,
                            is_private: is_method_private,
                            is_async,
                            is_extern: false,
                            is_unsafe: false,
                        };
                        if let Some(lowered) = self.lower_decl(m_decl)? {
                            lowered_methods.push(lowered);
                        }
                    }
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                let hir_with = with.into_iter().map(|w| w.name).collect();
                Ok(Some(Decl::Class {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    with: hir_with,
                    fields: lowered_fields,
                    static_fields: lowered_static,
                    const_fields: lowered_const,
                    methods: lowered_methods,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }

            ast::Decl::Actor {
                name,
                generic_params,
                with,
                fields,
                methods,
                is_private,
                annotations,
                span,
                ..
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                let mut lowered_fields = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    ty: field_ty,
                    default_value: field_val,
                    is_mut,
                    is_private: is_field_private,
                    annotations: field_annotations,
                } in fields.clone()
                {
                    let lowered_val = match field_val {
                        Some(v) => Some(self.lower_expr(v)?),
                        None => None,
                    };
                    lowered_fields.push(crate::hir::HirFieldDef {
                        name: field_name.name,
                        ty: field_ty,
                        default_value: lowered_val,
                        is_mut,
                        is_private: is_field_private,
                        annotations: self.lower_annotations(field_annotations)?,
                    });
                }

                let mut initializers = Vec::new();
                for pace_ast::FieldDef {
                    name: field_name,
                    default_value: field_val,
                    ..
                } in &fields
                {
                    if let Some(val) = field_val {
                        let lhs = ast::Expr::MemberAccess {
                            object: Box::new(ast::Expr::Ident(
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: field_name.span,
                                },
                                None,
                            )),
                            member: *field_name,
                            span: field_name.span,
                        };
                        let stmt = ast::Stmt::ExprStmt(
                            ast::Expr::Assign {
                                target: Box::new(lhs),
                                value: Box::new(val.clone()),
                                span: val.span(),
                            },
                            val.span(),
                        );
                        initializers.push(stmt);
                    }
                }

                let mut methods = methods;
                if !initializers.is_empty() {
                    let mut has_init = false;
                    for method in &mut methods {
                        if let ast::Decl::Function {
                            name: m_name, body, ..
                        } = method
                            && m_name.name == "init"
                        {
                            has_init = true;
                            for (i, init) in initializers.iter().enumerate() {
                                body.statements.insert(i, init.clone());
                            }
                        }
                    }
                    if !has_init {
                        let synthetic_init = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern("init"),
                                span,
                            },
                            generic_params: None,
                            params: vec![],
                            param_defaults: vec![],
                            return_type: None,
                            body: ast::Block {
                                statements: initializers,
                                span,
                            },
                            is_static: false,
                            annotations: vec![],
                            is_private: false,
                            is_async: false,
                            is_extern: false,
                            is_unsafe: false,
                            span,
                        };
                        methods.push(synthetic_init);
                    }
                }

                let mut lowered_methods = Vec::new();
                for method in methods {
                    if let ast::Decl::Function {
                        name: m_name,
                        generic_params: m_generic_params,
                        params,
                        param_defaults,
                        return_type,
                        body,
                        span: m_span,
                        is_static,
                        annotations,
                        is_private: is_method_private,
                        ..
                    } = method
                    {
                        let mut new_params = Vec::new();
                        let mut new_defaults = Vec::new();
                        if !is_static {
                            new_params.push((
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: m_name.span,
                                },
                                ast::Type::Named(name),
                            ));
                            new_defaults.push(None);
                        }
                        new_params.extend(params);
                        new_defaults.extend(param_defaults);
                        let new_return_type = match return_type {
                            Some(ast::Type::Generic(ref base, _, _))
                                if let ast::Type::Named(id) = &**base
                                    && id.name.as_str() == "Future" =>
                            {
                                return_type
                            }
                            Some(t) => Some(ast::Type::Generic(
                                Box::new(ast::Type::Named(ast::Ident {
                                    name: pace_span::intern("Future"),
                                    span: m_span,
                                })),
                                vec![t],
                                m_span,
                            )),
                            None => Some(ast::Type::Generic(
                                Box::new(ast::Type::Named(ast::Ident {
                                    name: pace_span::intern("Future"),
                                    span: m_span,
                                })),
                                vec![ast::Type::Named(ast::Ident {
                                    name: pace_span::intern("void"),
                                    span: m_span,
                                })],
                                m_span,
                            )),
                        };

                        let m_decl = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern(&format!("{}_{}", name.name, m_name.name)),
                                span: m_name.span,
                            },
                            generic_params: m_generic_params,
                            params: new_params,
                            param_defaults: new_defaults,
                            return_type: new_return_type,
                            body,
                            span: m_span,
                            is_static,
                            annotations,
                            is_private: is_method_private,
                            is_async: true, // Actor methods are ALWAYS implicitly async!
                            is_extern: false,
                            is_unsafe: false,
                        };
                        if let Some(lowered) = self.lower_decl(m_decl)? {
                            lowered_methods.push(lowered);
                        }
                    }
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                let hir_with = with.into_iter().map(|w| w.name).collect();
                Ok(Some(Decl::Actor {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    with: hir_with,
                    fields: lowered_fields,
                    methods: lowered_methods,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }

            ast::Decl::Trait {
                name,
                generic_params,
                methods,
                is_private,
                annotations,
                span,
                ..
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);

                let mut lowered_methods = Vec::new();
                for method in methods {
                    if let ast::Decl::Function {
                        name: m_name,
                        generic_params: m_generic_params,
                        params,
                        param_defaults,
                        return_type,
                        body,
                        span: m_span,
                        is_static,
                        annotations,
                        is_private: is_method_private,
                        is_async,
                        ..
                    } = method
                    {
                        let mut new_params = Vec::new();
                        let mut new_defaults = Vec::new();
                        if !is_static {
                            new_params.push((
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: m_name.span,
                                },
                                ast::Type::Named(name),
                            ));
                            new_defaults.push(None);
                        }
                        new_params.extend(params);
                        new_defaults.extend(param_defaults);
                        let m_decl = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern(&format!("{}_{}", name.name, m_name.name)),
                                span: m_name.span,
                            },
                            generic_params: m_generic_params,
                            params: new_params,
                            param_defaults: new_defaults,
                            return_type,
                            body,
                            span: m_span,
                            is_static,
                            annotations,
                            is_private: is_method_private,
                            is_async,
                            is_extern: false,
                            is_unsafe: false,
                        };
                        if let Some(lowered) = self.lower_decl(m_decl)? {
                            lowered_methods.push(lowered);
                        }
                    }
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                Ok(Some(Decl::Trait {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    methods: lowered_methods,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::Extension {
                name,
                generic_params,
                target_type,
                with,
                methods,
                is_private,
                annotations,
                span,
                ..
            } => {
                let id = self.generate_id();
                if let Some(ext_name) = name {
                    self.bind_global(ext_name.name, id);
                }

                let mut lowered_methods = Vec::new();
                for method in methods {
                    if let ast::Decl::Function {
                        name: m_name,
                        generic_params: m_generic_params,
                        params,
                        param_defaults,
                        return_type,
                        body,
                        span: m_span,
                        is_static,
                        annotations,
                        is_private: is_method_private,
                        is_async,
                        ..
                    } = method
                    {
                        let mut new_params = Vec::new();
                        let mut new_defaults = Vec::new();
                        if !is_static {
                            new_params.push((
                                ast::Ident {
                                    name: pace_span::intern("self"),
                                    span: m_name.span,
                                },
                                target_type.clone(),
                            ));
                            new_defaults.push(None);
                        }
                        new_params.extend(params);
                        new_defaults.extend(param_defaults);
                        let m_decl = ast::Decl::Function {
                            name: ast::Ident {
                                name: pace_span::intern(&format!(
                                    "__ext_{}_{}",
                                    id.0, m_name.name
                                )),
                                span: m_name.span,
                            },
                            generic_params: m_generic_params,
                            params: new_params,
                            param_defaults: new_defaults,
                            return_type,
                            body,
                            span: m_span,
                            is_static,
                            annotations,
                            is_private: is_method_private,
                            is_async,
                            is_extern: false,
                            is_unsafe: false,
                        };
                        if let Some(lowered) = self.lower_decl(m_decl)? {
                            lowered_methods.push(lowered);
                        }
                    }
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                let hir_with = with.into_iter().map(|w| w.name).collect();
                Ok(Some(Decl::Extension {
                    id,
                    name: name.map(|n| n.name),
                    generic_params: hir_generic_params,
                    target_type,
                    with: hir_with,
                    methods: lowered_methods,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::Expr(expr, span) => {
                let lowered = self.lower_expr(expr)?;
                Ok(Some(Decl::Expr(lowered, span)))
            }
            ast::Decl::Enum {
                name,
                generic_params,
                variants,
                is_private,
                annotations,
                span,
            } => {
                let id = self.generate_id();
                self.bind_global(name.name, id);
                let mut lowered_variants = Vec::new();
                for v in variants {
                    let var_id = self.generate_id();
                    self.bind_global(v.name.name, var_id);

                    let mut lowered_fields = None;
                    if let Some(fields) = v.fields {
                        let mut lf = Vec::new();
                        for (fname, fty) in fields {
                            lf.push((fname.name, fty));
                        }
                        lowered_fields = Some(lf);
                    }
                    lowered_variants.push(crate::hir::EnumVariant {
                        name: v.name.name,
                        id: var_id,
                        fields: lowered_fields,
                        annotations: self.lower_annotations(v.annotations)?,
                        span: v.span,
                    });
                }
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                Ok(Some(Decl::Enum {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    variants: lowered_variants,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::TypeAlias {
                name,
                generic_params,
                ty,
                is_private,
                annotations,
                span,
            } => {
                let id = self.generate_id();
                self.name_spans.insert(id, name.span);
                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                Ok(Some(Decl::TypeAlias {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    ty,
                    is_private,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
            ast::Decl::Function {
                name,
                generic_params,
                params,
                param_defaults,
                return_type,
                body,
                span,
                is_static,
                annotations,
                is_private,
                is_async,
                is_extern,
                is_unsafe,
            } => {
                let id = self.generate_id();
                self.name_spans.insert(id, name.span);
                // Lower default expressions before pushing the function's parameter scope
                // so defaults cannot reference sibling parameters.
                let mut lowered_defaults = Vec::with_capacity(param_defaults.len());
                for def in param_defaults {
                    lowered_defaults.push(match def {
                        Some(expr) => Some(self.lower_expr(expr)?),
                        None => None,
                    });
                }

                let outer_scope = self.push_scope();
                let mut lowered_params = Vec::new();
                for (param_name, param_ty) in params {
                    let param_id = self.generate_id();
                    self.bind_local(param_name.name, param_id);
                    self.name_spans.insert(param_id, param_name.span);
                    lowered_params.push((param_id, param_name.name, param_ty));
                }

                let lowered_body = self.lower_block(body)?;
                self.pop_scope(outer_scope);

                let hir_generic_params = generic_params.map(|params| {
                    params
                        .into_iter()
                        .map(|p| (p.name.name, p.trait_bounds, p.default))
                        .collect()
                });
                Ok(Some(Decl::Function {
                    id,
                    name: name.name,
                    generic_params: hir_generic_params,
                    params: lowered_params,
                    param_defaults: lowered_defaults,
                    return_type,
                    body: lowered_body,
                    is_static,
                    is_private,
                    is_async,
                    is_extern,
                    is_unsafe,
                    annotations: self.lower_annotations(annotations)?,
                    span,
                }))
            }
        }
    }
}
