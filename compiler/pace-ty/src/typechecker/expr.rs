use super::ResolvedField;
use pace_hir::Expr;
use std::collections::{HashMap, HashSet};

use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::TypeChecker;

impl TypeChecker {
    fn wrap_optional(ty: &Ty) -> Ty {
        if matches!(ty, Ty::Optional(_)) {
            ty.clone()
        } else {
            Ty::Optional(Box::new(ty.clone()))
        }
    }

    fn wrap_optional_member_ty(ty: Ty) -> Ty {
        match ty {
            Ty::Function(params, ret) => {
                let wrapped_ret = if matches!(*ret, Ty::Void | Ty::Never) {
                    *ret
                } else {
                    Self::wrap_optional(&ret)
                };
                Ty::Function(params, Box::new(wrapped_ret))
            }
            other => Self::wrap_optional(&other),
        }
    }

    fn is_optional_chain_expr(expr: &Expr) -> bool {
        match expr {
            Expr::OptionalMemberAccess { .. } | Expr::OptionalIndex { .. } => true,
            Expr::MemberAccess { object, .. } => Self::is_optional_chain_expr(object),
            Expr::Index { target, .. } => Self::is_optional_chain_expr(target),
            Expr::Call { callee, .. } => Self::is_optional_chain_expr(callee),
            _ => false,
        }
    }

    pub fn check_expr(&mut self, expr: &Expr) -> Result<Ty, String> {
        let res = self.check_expr_inner(expr);
        if let Ok(ty) = &res {
            let span = expr.span();
            let display = self.display_ty(ty);
            self.hover_info.insert(span, format!("```pace\n{}\n```", display));
        }
        res
    }

    fn check_expr_inner(&mut self, expr: &Expr) -> Result<Ty, String> {
        match expr {
            Expr::IntLiteral(..) => Ok(Ty::Int),
            Expr::FloatLiteral(..) => Ok(Ty::Float),
            Expr::BoolLiteral(..) => Ok(Ty::Bool),
            Expr::StringLiteral(..) => Ok(Ty::String),
            Expr::InterpolatedString(exprs, _) => {
                for expr in exprs {
                    self.check_expr(expr)?;
                }
                Ok(Ty::String)
            }
            Expr::Super(span) => {
                // Find "self" in current environment
                for (id, ty) in &self.env {
                    if let Some((_, name, _)) = self
                        .declared_bindings
                        .iter()
                        .find(|(b_id, _, _)| b_id == id)
                        && name == "self"
                        && let Ty::Class(class_id) = ty
                    {
                        if let Some(&parent_id) = self.class_parents.get(class_id) {
                            return Ok(Ty::Class(parent_id));
                        } else {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(
                                    "Cannot use 'super' in a class with no parent",
                                )
                                .with_span(*span),
                            );
                            return Err("Cannot use 'super' in a class with no parent".to_string());
                        }
                    }
                }
                self.reporter.report(
                    pace_errors::Diagnostic::error("Cannot use 'super' outside of a class method")
                        .with_span(*span),
                );
                Err("Cannot use 'super' outside of a class method".to_string())
            }
            Expr::Null(_span) => {
                if let Some(expected) = &self.current_expected_ty
                    && let Ty::Optional(_) = expected
                {
                    return Ok(expected.clone());
                }
                // Default to Option<Void> if context is unknown
                Ok(Ty::Optional(Box::new(Ty::Void)))
            }
            Expr::Ident(id, name, generic_args, span) => {
                self.used_bindings.insert(*id);
                if !self.initialized_bindings.contains(id)
                    && let Some((_, name, _)) = self
                        .declared_bindings
                        .iter()
                        .find(|(d_id, _, _)| d_id == id)
                {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Non-nullable variable '{}' must be assigned before it can be used",
                            name
                        ))
                        .with_span(*span)
                        .with_code(ErrorCode::UninitializedVariable),
                    );
                }
                let mangled_name = if let Some(curr) = &self.current_module {
                    if let Some(scope) = self.module_scopes.get(curr) {
                        scope
                            .visible_symbols
                            .get(&name.to_string())
                            .cloned()
                            .unwrap_or_else(|| name.to_string())
                    } else {
                        name.to_string()
                    }
                } else {
                    name.to_string()
                };

                if generic_args.is_some()
                    && (self.generic_templates.contains_key(&mangled_name)
                        || self.generic_templates.contains_key(name.as_str()))
                {
                    let gname = if self.generic_templates.contains_key(&mangled_name) {
                        &mangled_name
                    } else {
                        name.as_str()
                    };
                    if let Some(args) = generic_args {
                        let (inst_ty, mono_name) = self.instantiate_generic_named(gname, args)?;
                        self.env_insert(*id, inst_ty.clone());
                        self.local_types.insert(*id, inst_ty.clone());
                        self.resolved_global_names.insert(*id, mono_name);
                        return Ok(inst_ty);
                    }
                }

                if let Some(ty) = self.env.get(id).cloned() {
                    self.symbol_references.entry(*id).or_default().push(*span);
                    if let Some((_, _, decl_span)) = self.declared_bindings.iter().find(|(d_id, _, _)| d_id == id) {
                        self.definition_info.insert(*span, *decl_span);
                    }
                    if let Some(orig_ty) = self.local_types.get(id)
                        && matches!(orig_ty, Ty::Optional(_))
                        && !matches!(ty, Ty::Optional(_))
                    {
                        self.narrowed_ident_spans.insert(*span);
                    }
                    Ok(ty)
                } else if let Some(ty) = self.global_functions.get(&mangled_name).cloned() {
                    self.used_bindings_by_name.insert(name.to_string());
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.local_types.insert(*id, ty.clone());
                    if let Some(def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(*span, *def_span);
                    }
                    Ok(ty)
                } else if let Some(ty) = self.global_vars.get(&mangled_name).cloned() {
                    self.used_bindings_by_name.insert(name.to_string());
                    self.env_insert(*id, ty.clone());
                    self.local_types.insert(*id, ty.clone());
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    if let Some(def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(*span, *def_span);
                    }
                    Ok(ty)
                } else if let Some(&(hir_id, kind)) = self.named_types.get(&mangled_name) {
                    let ty = if kind == 0 {
                        Ty::Struct(hir_id)
                    } else if kind == 1 {
                        Ty::Class(hir_id)
                    } else if kind == 3 {
                        Ty::Actor(hir_id)
                    } else {
                        Ty::Enum(hir_id)
                    };
                    self.env_insert(*id, ty.clone());
                    self.local_types.insert(*id, ty.clone());
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    if let Some(def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(*span, *def_span);
                    }
                    Ok(ty)
                } else if self.generic_templates.contains_key(&mangled_name)
                    || self.generic_templates.contains_key(name.as_str())
                {
                    let gname = if self.generic_templates.contains_key(&mangled_name) {
                        &mangled_name
                    } else {
                        name.as_str()
                    };
                    if let Some(args) = generic_args {
                        let (inst_ty, mono_name) = self.instantiate_generic_named(gname, args)?;
                        self.env_insert(*id, inst_ty.clone());
                        self.local_types.insert(*id, inst_ty.clone());
                        self.resolved_global_names.insert(*id, mono_name);
                        return Ok(inst_ty);
                    }
                    if let Some(expected) = &self.current_expected_ty {
                        match expected {
                            Ty::Struct(hir_id) | Ty::Class(hir_id) => {
                                if let Some(constructor_ty) = self.env.get(hir_id).cloned() {
                                    Ok(constructor_ty)
                                } else {
                                    Err(format!(
                                        "Constructor not found for instantiated generic '{}'",
                                        name
                                    ))
                                }
                            }
                            _ => Ok(expected.clone()),
                        }
                    } else {
                        Err(format!("Cannot infer type for generic template '{}'", name))
                    }
                } else if name == "List" {
                    if let Some(args) = generic_args && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        let inst_ty = Ty::List(Box::new(inner));
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    if let Some(Ty::List(inner)) = &self.current_expected_ty {
                        let inst_ty = Ty::List(inner.clone());
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    return Err("List requires a type parameter, e.g. List<int>".to_string());
                } else if name == "Map" {
                    if let Some(args) = generic_args && args.len() == 2 {
                        let k = self.resolve_type(&args[0])?;
                        let v = self.resolve_type(&args[1])?;
                        self.validate_hashable_collection_key(&k, "Map")?;
                        let inst_ty = Ty::Map(Box::new(k), Box::new(v));
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                        self.validate_hashable_collection_key(k, "Map")?;
                        let inst_ty = Ty::Map(k.clone(), v.clone());
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    return Err("Map requires two type parameters, e.g. Map<int, int>".to_string());
                } else if name == "Set" {
                    if let Some(args) = generic_args && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        self.validate_hashable_collection_key(&inner, "Set")?;
                        let inst_ty = Ty::Set(Box::new(inner));
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    if let Some(Ty::Set(inner)) = &self.current_expected_ty {
                        self.validate_hashable_collection_key(inner, "Set")?;
                        let inst_ty = Ty::Set(inner.clone());
                        self.local_types.insert(*id, inst_ty.clone());
                        return Ok(inst_ty);
                    }
                    return Err("Set requires a type parameter, e.g. Set<int>".to_string());
                } else if name == "StringBuilder" {
                    let inst_ty = Ty::StringBuilder;
                    self.env_insert(*id, inst_ty.clone());
                    self.local_types.insert(*id, inst_ty.clone());
                    return Ok(inst_ty);
                } else {
                    let err_msg = format!("Cannot find value '{}' in this scope", name);
                    self.reporter
                        .report(Diagnostic::error(&err_msg).with_span(*span));
                    Err(err_msg)
                }
            }
            Expr::Unary { op, expr, .. } => {
                let inner_ty = self.check_expr(expr)?;
                match op {
                    pace_ast::UnaryOp::Neg => {
                        if inner_ty == Ty::Int || inner_ty == Ty::Float {
                            Ok(inner_ty)
                        } else {
                            Err(format!(
                                "Unary '-' requires int or float, found {}",
                                self.display_ty(&inner_ty)
                            ))
                        }
                    }
                    pace_ast::UnaryOp::Not => {
                        if inner_ty == Ty::Bool || inner_ty == Ty::Int {
                            Ok(Ty::Bool)
                        } else {
                            Err(format!(
                                "Unary '!' requires bool, found {}",
                                self.display_ty(&inner_ty)
                            ))
                        }
                    }
                }
            }
            Expr::Binary {
                left, op, right, ..
            } => {
                if matches!(op, pace_ast::BinaryOp::And | pace_ast::BinaryOp::Or) {
                    let left_ty = self.check_expr(left)?;
                    let (true_ids, false_ids) = self.extract_null_facts(left);
                    let pre_env = self.push_env_scope();
                    if *op == pace_ast::BinaryOp::And {
                        self.narrow_ids(&true_ids);
                    } else {
                        self.narrow_ids(&false_ids);
                    }
                    let right_res = self.check_expr(right);
                    self.pop_env_scope(pre_env);
                    let right_ty = right_res?;
                    return if left_ty == Ty::Bool && right_ty == Ty::Bool {
                        Ok(Ty::Bool)
                    } else {
                        Err(format!(
                            "Logical operators require bool operands, found {} and {}",
                            self.display_ty(&left_ty),
                            self.display_ty(&right_ty)
                        ))
                    };
                }
                if matches!(op, pace_ast::BinaryOp::NullCoalesce) {
                    let left_ty = self.check_expr_un_narrowed(left)?;
                    let right_ty = self.check_expr(right)?;
                    let inner = match &left_ty {
                        Ty::Optional(inner) => inner.as_ref(),
                        Ty::Result(ok_ty, _) => ok_ty.as_ref(),
                        _ => {
                            return Err(format!(
                                "Left side of '??' must be an optional or Result type, found {}",
                                self.display_ty(&left_ty)
                            ));
                        }
                    };
                    if right_ty == Ty::Never {
                        return Ok(inner.clone());
                    } else if matches!(&right_ty, Ty::Optional(r_inner) if **r_inner == Ty::Void) {
                        return Ok(Self::wrap_optional(inner));
                    } else if self.is_assignable(inner, &right_ty) {
                        return Ok(inner.clone());
                    } else if self.is_assignable(&right_ty, inner) {
                        return Ok(right_ty.clone());
                    } else if let Ty::Optional(r_inner) = &right_ty {
                        if self.is_assignable(inner, r_inner) {
                            return Ok(Self::wrap_optional(inner));
                        } else if self.is_assignable(r_inner, inner) {
                            return Ok(right_ty.clone());
                        }
                    }
                    return Err(format!(
                        "Type mismatch in '??': left is {}, but right is {}",
                        self.display_ty(&left_ty),
                        self.display_ty(&right_ty)
                    ));
                }
                let left_ty = self.check_expr(left)?;
                let right_ty = self.check_expr(right)?;

                match op {
                    pace_ast::BinaryOp::Add
                    | pace_ast::BinaryOp::Sub
                    | pace_ast::BinaryOp::Mul
                    | pace_ast::BinaryOp::Div
                    | pace_ast::BinaryOp::Mod => {
                        if left_ty == Ty::Int && right_ty == Ty::Int {
                            Ok(Ty::Int)
                        } else if left_ty == Ty::Float && right_ty == Ty::Float {
                            Ok(Ty::Float)
                        } else {
                            Err(format!(
                                "Type mismatch in binary operation: {} and {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                    pace_ast::BinaryOp::EqEq | pace_ast::BinaryOp::NotEq => {
                        if self.is_assignable(&left_ty, &right_ty)
                            || self.is_assignable(&right_ty, &left_ty)
                        {
                            Ok(Ty::Bool)
                        } else {
                            Err(format!(
                                "Cannot compare {} and {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                    pace_ast::BinaryOp::Gt
                    | pace_ast::BinaryOp::Lt
                    | pace_ast::BinaryOp::GtEq
                    | pace_ast::BinaryOp::LtEq => {
                        if left_ty == right_ty
                            && matches!(left_ty, Ty::Int | Ty::Float | Ty::String)
                        {
                            Ok(Ty::Bool)
                        } else {
                            Err(format!(
                                "Cannot order-compare {} and {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                    pace_ast::BinaryOp::And | pace_ast::BinaryOp::Or => {
                        if left_ty == Ty::Bool && right_ty == Ty::Bool {
                            Ok(Ty::Bool)
                        } else {
                            Err(format!(
                                "Logical operators require bool operands, found {} and {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                    pace_ast::BinaryOp::NullCoalesce => {
                        let inner = match &left_ty {
                            Ty::Optional(inner) => inner.as_ref(),
                            Ty::Result(ok_ty, _) => ok_ty.as_ref(),
                            _ => {
                                return Err(format!(
                                    "Left side of '??' must be an optional or Result type, found {}",
                                    self.display_ty(&left_ty)
                                ));
                            }
                        };
                        if right_ty == Ty::Never {
                            Ok(inner.clone())
                        } else if matches!(&right_ty, Ty::Optional(r_inner) if **r_inner == Ty::Void) {
                            Ok(Self::wrap_optional(inner))
                        } else if self.is_assignable(inner, &right_ty) {
                            Ok(inner.clone())
                        } else if self.is_assignable(&right_ty, inner) {
                            Ok(right_ty.clone())
                        } else if let Ty::Optional(r_inner) = &right_ty {
                            if self.is_assignable(inner, r_inner) {
                                Ok(Self::wrap_optional(inner))
                            } else if self.is_assignable(r_inner, inner) {
                                Ok(right_ty.clone())
                            } else {
                                Err(format!(
                                    "Type mismatch in '??': left is {}, but right is {}",
                                    self.display_ty(&left_ty),
                                    self.display_ty(&right_ty)
                                ))
                            }
                        } else {
                            Err(format!(
                                "Type mismatch in '??': left is {}, but right is {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                }
            }
            Expr::OptionalMemberAccess { object, member, span } => {
                let obj_ty = self.check_expr_un_narrowed(object)?;
                if let Ty::Optional(inner) = obj_ty {
                    let member_ty = self.check_member_on_ty(*inner, member, *span)?;
                    Ok(Self::wrap_optional_member_ty(member_ty))
                } else {
                    Err(format!(
                        "Left side of '?.' must be an optional type, found {}",
                        self.display_ty(&obj_ty)
                    ))
                }
            }
            Expr::MemberAccess {
                object,
                member,
                span,
            } => {
                // Intercept module aliases (e.g. `d.hello` where `d` is an alias for `demo_lib`)
                if let Expr::Ident(id, name, _, _) = &**object
                    && let Some(curr) = &self.current_module
                    && let Some(scope) = self.module_scopes.get(curr)
                    && let Some((target_module, alias_filter)) = scope.aliases.get(&name.to_string())
                {
                    // It IS a module alias access!
                    let allowed_by_filter = match alias_filter {
                        None => true,
                        Some(pace_hir::ImportFilter::Show(names)) => {
                            names.iter().any(|n| n.as_str() == member.as_str())
                        }
                        Some(pace_hir::ImportFilter::Hide(names)) => {
                            !names.iter().any(|n| n.as_str() == member.as_str())
                        }
                    };
                    if !allowed_by_filter {
                        let err = format!(
                            "Symbol '{}' is hidden by import filter on alias '{}'",
                            member, name
                        );
                        self.reporter.report(Diagnostic::error(&err).with_span(*span));
                        return Err(err);
                    }
                    if let Some(target_scope) = self.module_scopes.get(target_module) {
                        if target_scope.private_symbols.contains(&member.to_string()) {
                            let err = format!(
                                "Symbol '{}' is private in module '{}'",
                                member, target_module
                            );
                            self.reporter.report(Diagnostic::error(&err).with_span(*span));
                            return Err(err);
                        }
                        if let Some(mangled_name) =
                            target_scope.exported_symbols.get(&member.to_string())
                        {
                        // The object is a module reference. Record the target module so MirBuilder can use it.
                        self.resolved_global_names
                            .insert(*id, target_module.to_string());
                        self.used_bindings_by_name.insert(member.to_string());

                        if let Some(ty) = self.global_functions.get(mangled_name).cloned() {
                            if let Some(def_span) = self.global_spans.get(mangled_name) {
                                self.definition_info.insert(*span, *def_span);
                            }
                            return Ok(ty);
                        } else if let Some(ty) = self.global_vars.get(mangled_name).cloned() {
                            if let Some(def_span) = self.global_spans.get(mangled_name) {
                                self.definition_info.insert(*span, *def_span);
                            }
                            return Ok(ty);
                        } else if let Some(&(hir_id, kind)) = self.named_types.get(mangled_name) {
                            let ty = if kind == 0 {
                                Ty::Struct(hir_id)
                            } else if kind == 1 {
                                Ty::Class(hir_id)
                            } else {
                                Ty::Enum(hir_id)
                            };
                            if let Some(def_span) = self.global_spans.get(mangled_name) {
                                self.definition_info.insert(*span, *def_span);
                            }
                            return Ok(ty);
                        }
                    }
                }
                }

                let obj_ty = self.check_expr(object)?;
                if let Ty::Optional(inner) = &obj_ty
                    && Self::is_optional_chain_expr(object)
                {
                    let member_ty = self.check_member_on_ty((**inner).clone(), member, *span)?;
                    return Ok(Self::wrap_optional_member_ty(member_ty));
                }
                self.check_member_on_ty(obj_ty, member, *span)
            }
            Expr::Call { callee, args, span } => {
                let mut generic_instantiation = None;
                if let Expr::Ident(callee_id, name, generic_args, _) = &**callee {
                    let mangled_name = if let Some(curr) = &self.current_module {
                        if let Some(scope) = self.module_scopes.get(curr) {
                            scope
                                .visible_symbols
                                .get(&name.to_string())
                                .cloned()
                                .unwrap_or_else(|| name.to_string())
                        } else {
                            name.to_string()
                        }
                    } else {
                        name.to_string()
                    };
                    let gname = if self.generic_templates.contains_key(&mangled_name) {
                        Some(mangled_name.as_str())
                    } else if self.generic_templates.contains_key(name.as_str()) {
                        Some(name.as_str())
                    } else {
                        None
                    };
                    if let (Some(explicit_args), Some(gname)) = (generic_args, gname) {
                        if let Ok((func_ty, mono_name)) =
                            self.instantiate_generic_named(gname, explicit_args)
                        {
                            self.used_bindings.insert(*callee_id);
                            self.used_bindings_by_name.insert(name.to_string());
                            self.resolved_global_names.insert(*callee_id, mono_name);
                            generic_instantiation = Some(func_ty);
                        }
                    } else if let Some(gname) = gname
                        && self.generic_templates.contains_key(gname)
                    {
                        let template = self
                            .generic_templates
                            .get(gname)
                            .unwrap()
                            .clone();
                        if let pace_hir::Decl::Function {
                            generic_params,
                            params,
                            ..
                        } = template
                        {
                            let generic_params = generic_params.unwrap_or_default();
                            let mut inferred_args = std::collections::HashMap::new();
                            for (i, pace_hir::HirCallArg { expr: arg_expr, .. }) in
                                args.iter().enumerate()
                            {
                                if i < params.len() {
                                    let arg_ty = self.check_expr(arg_expr)?;
                                    let (_, _, param_ty) = &params[i];
                                    infer_generic_args_from_param(
                                        param_ty,
                                        &arg_ty,
                                        &generic_params,
                                        &self.named_types,
                                        &mut inferred_args,
                                    );
                                }
                            }

                            let mut ast_args = Vec::new();
                            for (param_name, _, _) in &generic_params {
                                if let Some(ty) = inferred_args.get(&param_name.to_string())
                                    && let Some(ast_ty) =
                                        ty_to_ast_type(ty, &self.named_types, *span)
                                {
                                    ast_args.push(ast_ty);
                                }
                            }

                            if ast_args.len() == generic_params.len()
                                && let Ok((func_ty, mono_name)) =
                                    self.instantiate_generic_named(gname, &ast_args)
                            {
                                self.used_bindings.insert(*callee_id);
                                self.used_bindings_by_name.insert(name.to_string());
                                self.resolved_global_names.insert(*callee_id, mono_name);
                                generic_instantiation = Some(func_ty);
                            }
                        }
                    }
                } else if let Expr::MemberAccess { object, member, .. }
                | Expr::OptionalMemberAccess { object, member, .. } = &**callee
                    && matches!(member.as_str(), "len" | "isEmpty" | "isNotEmpty")
                    && args.is_empty()
                {
                    let obj_ty = self.check_expr(object)?;
                    let is_opt = matches!(&**callee, Expr::OptionalMemberAccess { .. })
                        || Self::is_optional_chain_expr(object);
                    let target_ty = match &obj_ty {
                        Ty::Optional(inner) if is_opt => inner.as_ref(),
                        _ => &obj_ty,
                    };
                    if matches!(
                        target_ty,
                        Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::String | Ty::StringBuilder
                    ) {
                        let base = if member == "len" { Ty::Int } else { Ty::Bool };
                        return Ok(if matches!(&obj_ty, Ty::Optional(_)) && is_opt {
                            Self::wrap_optional(&base)
                        } else {
                            base
                        });
                    }
                } else if let Expr::MemberAccess { object, member, .. } = &**callee
                    && (member == "map" || member == "reduce")
                {
                    let obj_ty = self.check_expr(object)?;
                    if let Ty::List(elem_ty) = obj_ty {
                        if member == "map" {
                            if args.len() != 1 {
                                return Err(format!(
                                    "List.map() expects 1 argument, found {}",
                                    args.len()
                                ));
                            }
                            let fn_ty = self.check_expr(&args[0].expr)?;
                            let (params, ret) = match fn_ty {
                                Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                                other => {
                                    return Err(format!(
                                        "List.map() requires a function or closure, found {}",
                                        self.display_ty(&other)
                                    ));
                                }
                            };
                            if params.len() != 1 {
                                return Err(format!(
                                    "List.map() callback must take 1 parameter, found {}",
                                    params.len()
                                ));
                            }
                            if !self.is_assignable(&params[0], &elem_ty) {
                                return Err(format!(
                                    "List.map() callback parameter type mismatch: expected {}, found {}",
                                    self.display_ty(&elem_ty),
                                    self.display_ty(&params[0])
                                ));
                            }
                            return Ok(Ty::List(ret));
                        } else if member == "reduce" {
                            if args.len() != 2 {
                                return Err(format!(
                                    "List.reduce() expects 2 arguments, found {}",
                                    args.len()
                                ));
                            }
                            let init_ty = self.check_expr(&args[0].expr)?;
                            let fn_ty = self.check_expr(&args[1].expr)?;
                            let (params, ret) = match fn_ty {
                                Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                                other => {
                                    return Err(format!(
                                        "List.reduce() requires a function or closure, found {}",
                                        self.display_ty(&other)
                                    ));
                                }
                            };
                            if params.len() != 2 {
                                return Err(format!(
                                    "List.reduce() callback must take 2 parameters, found {}",
                                    params.len()
                                ));
                            }
                            if !self.is_assignable(&params[0], &init_ty) {
                                return Err(format!(
                                    "List.reduce() accumulator parameter type mismatch: expected {}, found {}",
                                    self.display_ty(&init_ty),
                                    self.display_ty(&params[0])
                                ));
                            }
                            if !self.is_assignable(&params[1], &elem_ty) {
                                return Err(format!(
                                    "List.reduce() element parameter type mismatch: expected {}, found {}",
                                    self.display_ty(&elem_ty),
                                    self.display_ty(&params[1])
                                ));
                            }
                            if !self.is_assignable(&init_ty, &ret) {
                                return Err(format!(
                                    "List.reduce() callback return type mismatch: expected {}, found {}",
                                    self.display_ty(&init_ty),
                                    self.display_ty(&ret)
                                ));
                            }
                            return Ok(*ret);
                        }
                    }
                }

                let callee_ty = if let Some(ty) = generic_instantiation {
                    ty
                } else {
                    self.check_expr(callee)?
                };

                if let Ty::Struct(id) = callee_ty {
                    let mut struct_name = "";
                    for (name, &(nid, _)) in &self.named_types {
                        if nid == id {
                            struct_name = name;
                            break;
                        }
                    }
                    let init_name = format!("{}_init", struct_name);

                    if let Some(Ty::Function(param_tys, _)) =
                        self.methods_env.get(&init_name).cloned()
                    {
                        let p_names = self.fn_param_names.get(&init_name).cloned();
                        let p_names_slice = p_names.as_deref().map(|ns| {
                            if ns.first().map(|s| s.as_str()) == Some("self") {
                                &ns[1..]
                            } else {
                                ns
                            }
                        });
                        self.check_named_or_positional_args(
                            args,
                            &param_tys[1..],
                            p_names_slice,
                            &init_name,
                            *span,
                        )?;
                        return Ok(Ty::Struct(id));
                    }

                    let def_fields = match self.struct_defs.get(&id) {
                        Some(fields) => fields.clone(),
                        None => {
                            let type_name = if struct_name.is_empty() {
                                format!("{:?}", id)
                            } else {
                                struct_name.to_string()
                            };
                            self.reporter.report(
                                Diagnostic::error(format!("Undefined struct: '{}'", type_name))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UndefinedType),
                            );
                            return Err(format!("Undefined struct: '{}'", type_name));
                        }
                    };
                    let mut def_map: std::collections::HashMap<_, _> = def_fields
                        .into_iter()
                        .map(|f| (f.name.clone(), f.ty.clone()))
                        .collect();
                    for pace_hir::HirCallArg { label, expr: fexpr } in args {
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = label
                            .as_ref()
                            .and_then(|fname| def_map.get(fname.as_str()).cloned());
                        let fty = self.check_expr(fexpr)?;
                        self.current_expected_ty = prev_expected;
                        if let Some(fname) = label {
                            if let Some(expected_ty) = def_map.remove(fname.as_str()) {
                                if !self.is_assignable(&expected_ty, &fty) {
                                    self.reporter.report(
                                        Diagnostic::error(format!(
                                            "Field '{}' expects type {}, got {}",
                                            fname,
                                            self.display_ty(&expected_ty),
                                            self.display_ty(&fty)
                                        ))
                                        .with_span(*span)
                                        .with_code(ErrorCode::TypeMismatch),
                                    );
                                    return Err(format!(
                                        "Field '{}' expects type {}, got {}",
                                        fname,
                                        self.display_ty(&expected_ty),
                                        self.display_ty(&fty)
                                    ));
                                }
                            } else {
                                self.reporter.report(
                                    Diagnostic::error(format!(
                                        "Unknown field '{}' in instantiation",
                                        fname
                                    ))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UnknownField),
                                );
                                return Err(format!("Unknown field '{}' in instantiation", fname));
                            }
                        } else {
                            self.reporter.report(
                                Diagnostic::error("Struct instantiation requires named arguments")
                                    .with_span(*span)
                                    .with_code(ErrorCode::InvalidArguments),
                            );
                            return Err("Struct instantiation requires named arguments".to_string());
                        }
                    }
                    def_map.retain(|_, ty| !matches!(ty, Ty::Optional(_)));
                    if !def_map.is_empty() {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Missing fields in struct instantiation: {:?}",
                                def_map.keys()
                            ))
                            .with_span(*span)
                            .with_code(ErrorCode::MissingFields),
                        );
                        return Err(format!(
                            "Missing fields in struct instantiation: {:?}",
                            def_map.keys()
                        ));
                    }
                    return Ok(Ty::Struct(id));
                }

                if let Ty::Class(id) | Ty::Actor(id) = callee_ty {
                    let is_actor = matches!(callee_ty, Ty::Actor(_));
                    let mut class_name = "";
                    for (name, &(nid, _)) in &self.named_types {
                        if nid == id {
                            class_name = name;
                            break;
                        }
                    }
                    let init_name = format!("{}_init", class_name);

                    if let Some(Ty::Function(param_tys, _)) =
                        self.methods_env.get(&init_name).cloned()
                    {
                        let p_names = self.fn_param_names.get(&init_name).cloned();
                        let p_names_slice = p_names.as_deref().map(|ns| {
                            if ns.first().map(|s| s.as_str()) == Some("self") {
                                &ns[1..]
                            } else {
                                ns
                            }
                        });
                        self.check_named_or_positional_args(
                            args,
                            &param_tys[1..],
                            p_names_slice,
                            &init_name,
                            *span,
                        )?;
                        if is_actor { return Ok(Ty::Actor(id)); } else { return Ok(Ty::Class(id)); }
                    }

                    let def_fields = match self.class_defs.get(&id) {
                        Some(fields) => fields.clone(),
                        None => {
                            let type_name = if class_name.is_empty() {
                                format!("{:?}", id)
                            } else {
                                class_name.to_string()
                            };
                            self.reporter.report(
                                Diagnostic::error(format!("Undefined class: '{}'", type_name))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UndefinedType),
                            );
                            return Err(format!("Undefined class: '{}'", type_name));
                        }
                    };
                    let mut def_map: std::collections::HashMap<_, _> = def_fields
                        .into_iter()
                        .map(|f| (f.name.clone(), f.ty.clone()))
                        .collect();
                    for pace_hir::HirCallArg { label, expr: fexpr } in args {
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = label
                            .as_ref()
                            .and_then(|fname| def_map.get(fname.as_str()).cloned());
                        let fty = self.check_expr(fexpr)?;
                        self.current_expected_ty = prev_expected;
                        if let Some(fname) = label {
                            if let Some(expected_ty) = def_map.remove(fname.as_str()) {
                                if !self.is_assignable(&expected_ty, &fty) {
                                    self.reporter.report(
                                        Diagnostic::error(format!(
                                            "Field '{}' expects type {}, got {}",
                                            fname,
                                            self.display_ty(&expected_ty),
                                            self.display_ty(&fty)
                                        ))
                                        .with_span(*span)
                                        .with_code(ErrorCode::TypeMismatch),
                                    );
                                    return Err(format!(
                                        "Field '{}' expects type {}, got {}",
                                        fname,
                                        self.display_ty(&expected_ty),
                                        self.display_ty(&fty)
                                    ));
                                }
                            } else {
                                self.reporter.report(
                                    Diagnostic::error(format!(
                                        "Unknown field '{}' in instantiation",
                                        fname
                                    ))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UnknownField),
                                );
                                return Err(format!("Unknown field '{}' in instantiation", fname));
                            }
                        } else {
                            self.reporter.report(
                                Diagnostic::error("Class instantiation requires named arguments")
                                    .with_span(*span)
                                    .with_code(ErrorCode::InvalidArguments),
                            );
                            return Err("Class instantiation requires named arguments".to_string());
                        }
                    }
                    def_map.retain(|_, ty| !matches!(ty, Ty::Optional(_)));
                    if !def_map.is_empty() {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Missing fields in class instantiation: {:?}",
                                def_map.keys()
                            ))
                            .with_span(*span)
                            .with_code(ErrorCode::MissingFields),
                        );
                        return Err(format!(
                            "Missing fields in class instantiation: {:?}",
                            def_map.keys()
                        ));
                    }
                    if is_actor { return Ok(Ty::Actor(id)); } else { return Ok(Ty::Class(id)); }
                }

                if let Ty::Function(_, ret_ty) = &callee_ty
                    && let Ty::Enum(enum_id) = **ret_ty
                    && match &**callee {
                        Expr::MemberAccess { member, .. } => self
                            .enum_defs
                            .get(&enum_id)
                            .is_some_and(|vs| vs.iter().any(|v| v.name == *member)),
                        Expr::Ident(id, name, _, _) => {
                            !self.resolved_global_names.contains_key(id)
                                && self
                                    .enum_defs
                                    .get(&enum_id)
                                    .is_some_and(|vs| vs.iter().any(|v| v.name == *name))
                        }
                        _ => false,
                    }
                {
                    // Enum variant instantiation!
                    let variants = match self.enum_defs.get(&enum_id) {
                        Some(v) => v,
                        None => {
                            let mut enum_name = String::new();
                            for (name, &(nid, _)) in &self.named_types {
                                if nid == enum_id {
                                    enum_name = name.clone();
                                    break;
                                }
                            }
                            let type_name = if enum_name.is_empty() {
                                format!("{:?}", enum_id)
                            } else {
                                enum_name
                            };
                            self.reporter.report(
                                Diagnostic::error(format!("Undefined enum: '{}'", type_name))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UndefinedType),
                            );
                            return Err(format!("Undefined enum: '{}'", type_name));
                        }
                    };
                    let mut variant_name = "";
                    if let Expr::MemberAccess { member, .. } = &**callee {
                        variant_name = member;
                    }
                    let mut def_fields = Vec::new();
                    for v in variants {
                        if v.name == variant_name
                            && let Some(f) = &v.fields
                        {
                            def_fields = f.clone();
                        }
                    }
                    let mut def_map = std::collections::HashMap::new();
                    for (n, t) in def_fields {
                        def_map.insert(n, self.resolve_type(&t)?);
                    }
                    for pace_hir::HirCallArg { label, expr: fexpr } in args {
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = label
                            .as_ref()
                            .and_then(|fname| def_map.get(fname).cloned());
                        let fty = self.check_expr(fexpr)?;
                        self.current_expected_ty = prev_expected;
                        if let Some(fname) = label {
                            if let Some(expected_ty) = def_map.remove(fname) {
                                if !self.is_assignable(&expected_ty, &fty) {
                                    self.reporter.report(
                                        Diagnostic::error(format!(
                                            "Field '{}' expects type {}, got {}",
                                            fname,
                                            self.display_ty(&expected_ty),
                                            self.display_ty(&fty)
                                        ))
                                        .with_span(*span)
                                        .with_code(ErrorCode::TypeMismatch),
                                    );
                                    return Err(format!(
                                        "Field '{}' expects type {}, got {}",
                                        fname,
                                        self.display_ty(&expected_ty),
                                        self.display_ty(&fty)
                                    ));
                                }
                            } else {
                                self.reporter.report(
                                    Diagnostic::error(format!(
                                        "Unknown field '{}' in variant instantiation",
                                        fname
                                    ))
                                    .with_span(*span)
                                    .with_code(ErrorCode::UnknownField),
                                );
                                return Err(format!(
                                    "Unknown field '{}' in variant instantiation",
                                    fname
                                ));
                            }
                        } else {
                            self.reporter.report(
                                Diagnostic::error("Variant instantiation requires named arguments")
                                    .with_span(*span)
                                    .with_code(ErrorCode::InvalidArguments),
                            );
                            return Err(
                                "Variant instantiation requires named arguments".to_string()
                            );
                        }
                    }
                    def_map.retain(|_, ty| !matches!(ty, Ty::Optional(_)));
                    if !def_map.is_empty() {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Missing fields in variant instantiation: {:?}",
                                def_map.keys()
                            ))
                            .with_span(*span)
                            .with_code(ErrorCode::MissingFields),
                        );
                        return Err(format!(
                            "Missing fields in variant instantiation: {:?}",
                            def_map.keys()
                        ));
                    }
                    return Ok(Ty::Enum(enum_id));
                }

                if let Ty::Function(ref param_tys, _) | Ty::Closure(ref param_tys, _) = callee_ty {
                    let (fn_key, p_names) = self.resolve_callee_param_names(callee);
                    let is_super_call = matches!(
                        &**callee,
                        Expr::MemberAccess { object, .. } if matches!(&**object, Expr::Super(_))
                    );
                    let has_self_param = is_super_call
                        || p_names
                            .as_ref()
                            .is_some_and(|ns| ns.first().map(|s| s.as_str()) == Some("self"));
                    let effective_param_tys = if has_self_param && !param_tys.is_empty() {
                        &param_tys[1..]
                    } else {
                        param_tys.as_slice()
                    };
                    let p_names_slice = p_names.as_deref().map(|ns| {
                        if ns.first().map(|s| s.as_str()) == Some("self") {
                            &ns[1..]
                        } else {
                            ns
                        }
                    });
                    self.check_named_or_positional_args(
                        args,
                        effective_param_tys,
                        p_names_slice,
                        &fn_key,
                        *span,
                    )?;
                } else {
                    for pace_hir::HirCallArg { expr: arg, .. } in args {
                        self.check_expr(arg)?;
                    }
                }
                self.function_calls.push((*span, callee_ty.clone()));
                if let Ty::Function(_, ret_ty) | Ty::Closure(_, ret_ty) = callee_ty {
                    return Ok(*ret_ty);
                }
                if let Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::StringBuilder = callee_ty {
                    if !args.is_empty() {
                        return Err(format!(
                            "{}() takes 0 arguments, found {}",
                            self.display_ty(&callee_ty),
                            args.len()
                        ));
                    }
                    return Ok(callee_ty);
                }
                Ok(Ty::Int) // Fallback for MVP
            }
            Expr::BuiltinCall(name, args, _) => {
                let mut arg_types = Vec::new();
                for arg in args {
                    arg_types.push(self.check_expr(arg)?);
                }

                if name == "print" || name == "println" {
                    if arg_types.len() != 1 {
                        return Err(format!("{} takes exactly 1 argument", name));
                    }
                    Ok(Ty::Int)
                } else if name.as_str().starts_with("pace_") {
                    match name.as_str() {
                        "pace_eprintln" | "pace_env_set" | "pace_env_remove" | "pace_time_sleep_ms"
                        | "pace_test_mark_used" | "pace_test_mark_finished" => Ok(Ty::Void),
                        "pace_process_exit" => Ok(Ty::Never),
                        "pace_file_exists" | "pace_dir_exists" | "pace_env_has" => Ok(Ty::Bool),
                        "pace_time_now_ms" | "pace_time_monotonic_ms" | "pace_os_cpus" | "pace_os_pid" => Ok(Ty::Int),
                        "pace_os_name" | "pace_os_arch" | "pace_os_temp_dir" | "pace_process_cwd"
                        | "pace_path_join" | "pace_path_dirname" | "pace_path_basename" | "pace_path_ext" => Ok(Ty::String),
                        "pace_env_get" | "pace_os_home_dir" => Ok(Ty::Optional(Box::new(Ty::String))),
                        "pace_env_vars" => Ok(Ty::Map(Box::new(Ty::String), Box::new(Ty::String))),
                        "pace_process_args" => Ok(Ty::List(Box::new(Ty::String))),
                        "pace_read_line" | "pace_file_read_text" => {
                            Ok(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
                        }
                        "pace_file_size" | "pace_process_exec" => {
                            Ok(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
                        }
                        "pace_dir_list" | "pace_process_run_raw" | "pace_process_run_args" => {
                            Ok(Ty::Result(Box::new(Ty::List(Box::new(Ty::String))), Box::new(Ty::String)))
                        }
                        "pace_file_write_text" | "pace_file_append_text" | "pace_file_remove"
                        | "pace_file_copy" | "pace_file_move" | "pace_dir_make" | "pace_dir_remove" => {
                            Ok(Ty::Result(Box::new(Ty::Void), Box::new(Ty::String)))
                        }
                        "pace_math_sqrt" | "pace_math_pow" | "pace_math_abs"
                        | "pace_math_round" | "pace_math_floor" | "pace_math_ceil"
                        | "pace_math_sin" | "pace_math_cos" | "pace_math_tan" => Ok(Ty::Float),
                        _ => Err(format!("Unknown runtime builtin '{}'", name)),
                    }
                } else if name == "assert" {
                    if arg_types.is_empty() || arg_types.len() > 2 {
                        return Err("assert takes 1 or 2 arguments: assert(condition, [message])".to_string());
                    }
                    if !matches!(arg_types[0], Ty::Bool | Ty::Int) {
                        return Err("assert condition must evaluate to a boolean".to_string());
                    }
                    if arg_types.len() == 2 && !matches!(arg_types[1], Ty::String) {
                        return Err("assert message must be a string".to_string());
                    }
                    if let Some(cond_expr) = args.first() {
                        let (true_ids, _) = self.extract_null_facts(cond_expr);
                        self.narrow_ids(&true_ids);
                    }
                    Ok(Ty::Void)
                } else if name == "panic" {
                    if arg_types.len() != 1 || arg_types[0] != Ty::String {
                        return Err("panic takes exactly 1 string argument: panic(message)".to_string());
                    }
                    Ok(Ty::Never)
                } else if name == "sleep" {
                    if arg_types.len() != 1 {
                        return Err(format!("{} takes exactly 1 argument", name));
                    }
                    if !matches!(arg_types[0], Ty::Int) {
                        return Err(format!("{} takes an int", name));
                    }
                    Ok(Ty::Future(Box::new(Ty::Void)))
                } else if name == "ok" {
                    if arg_types.len() > 1 {
                        return Err("ok() takes 0 or 1 arguments".to_string());
                    }
                    let mut expected = self
                        .current_expected_ty
                        .as_ref()
                        .or(self.current_return_ty.as_ref())
                        .cloned();
                    if let Some(Ty::Future(inner)) = expected {
                        expected = Some(*inner);
                    }
                    if let Some(Ty::Result(ok_ty, err_ty)) = expected {
                        let actual_ok = arg_types.first().cloned().unwrap_or(Ty::Void);
                        if !self.is_assignable(&ok_ty, &actual_ok) {
                            return Err(format!(
                                "Type mismatch in ok(): expected {}, found {}",
                                self.display_ty(&ok_ty),
                                self.display_ty(&actual_ok)
                            ));
                        }
                        Ok(Ty::Result(ok_ty, err_ty))
                    } else {
                        let val_ty = arg_types.first().cloned().unwrap_or(Ty::Void);
                        Ok(Ty::Result(Box::new(val_ty), Box::new(Ty::Never)))
                    }
                } else if name == "error" {
                    if arg_types.len() != 1 {
                        return Err("error() takes exactly 1 argument".to_string());
                    }
                    let mut expected = self
                        .current_expected_ty
                        .as_ref()
                        .or(self.current_return_ty.as_ref())
                        .cloned();
                    if let Some(Ty::Future(inner)) = expected {
                        expected = Some(*inner);
                    }
                    if let Some(Ty::Result(ok_ty, err_ty)) = expected {
                        if !self.is_assignable(&err_ty, &arg_types[0]) {
                            return Err(format!(
                                "Type mismatch in error(): expected {}, found {}",
                                self.display_ty(&err_ty),
                                self.display_ty(&arg_types[0])
                            ));
                        }
                        Ok(Ty::Result(ok_ty, err_ty))
                    } else {
                        Ok(Ty::Result(Box::new(Ty::Never), Box::new(arg_types[0].clone())))
                    }
                } else {
                    Err(format!("Unknown builtin: {}", name))
                }
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                span,
            } => {
                let cond_ty = self.check_expr(cond)?;
                if cond_ty != Ty::Bool {
                    let msg = format!(
                        "'if' condition must be bool, found {}",
                        self.display_ty(&cond_ty)
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(*span)
                            .with_code(ErrorCode::TypeMismatch),
                    );
                    return Err(msg);
                }
                let (true_ids, false_ids) = self.extract_null_facts(cond);
                let pre_env = self.push_env_scope();

                self.narrow_ids(&true_ids);
                self.check_block(then_block, None)?;
                let then_diverges = self.block_always_diverges(then_block);
                let mut mutated = HashSet::new();
                self.collect_mutated_vars_in_block(then_block, &mut mutated);

                self.pop_env_scope(pre_env);
                let mut else_diverges = false;
                if let Some(else_b) = else_block {
                    self.narrow_ids(&false_ids);
                    self.check_block(else_b, None)?;
                    else_diverges = self.block_always_diverges(else_b);
                    self.collect_mutated_vars_in_block(else_b, &mut mutated);
                }

                self.pop_env_scope(pre_env);
                if then_diverges && !else_diverges {
                    self.narrow_ids(&false_ids);
                } else if else_diverges && !then_diverges {
                    self.narrow_ids(&true_ids);
                }
                for mid in mutated {
                    if let Some(orig) = self.local_types.get(&mid).cloned() {
                        self.env_insert(mid, orig);
                    }
                }
                Ok(Ty::Void)
            }
            Expr::While { cond, body, span } => {
                let cond_ty = self.check_expr(cond)?;
                if cond_ty != Ty::Bool {
                    let msg = format!(
                        "'while' condition must be bool, found {}",
                        self.display_ty(&cond_ty)
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(*span)
                            .with_code(ErrorCode::TypeMismatch),
                    );
                    return Err(msg);
                }
                let (true_ids, _) = self.extract_null_facts(cond);
                let pre_env = self.push_env_scope();
                self.narrow_ids(&true_ids);
                self.loop_depth += 1;
                let res = self.check_block(body, None);
                self.loop_depth -= 1;
                self.pop_env_scope(pre_env);
                let mut mutated = HashSet::new();
                self.collect_mutated_vars_in_block(body, &mut mutated);
                for mid in mutated {
                    if let Some(orig) = self.local_types.get(&mid).cloned() {
                        self.env_insert(mid, orig);
                    }
                }
                res?;
                Ok(Ty::Void)
            }
            Expr::Assign {
                target,
                value,
                span,
            } => {
                // Determine target type without checking initialization for Idents
                let target_ty = match &**target {
                    Expr::Ident(id, _, _, _) => {
                        self.used_bindings.insert(*id);
                        self.local_types
                            .get(id)
                            .or_else(|| self.env.get(id))
                            .cloned()
                            .ok_or("Cannot infer type for unbound variable".to_string())?
                    }
                    _ => self.check_expr(target)?,
                };

                // Mutability check
                if let Expr::Ident(id, _, _, _) = &**target {
                    let was_initialized = self.initialized_bindings.contains(id);
                    self.initialized_bindings.insert(*id); // Mark as initialized upon assignment
                    if let Some(&is_mut) = self.mutability_env.get(id)
                        && !is_mut
                        && was_initialized
                    {
                        self.reporter.report(Diagnostic::error("Cannot reassign immutable variable")
                                .with_span(*span)
                                .with_code(ErrorCode::ImmutableAssignment)
                                .with_hint("Declare this variable with 'var' instead of 'let' to make it mutable"));
                    }
                } else if let Expr::MemberAccess { object, member, .. } = &**target {
                    if let Expr::Ident(id, _, _, _) = &**object
                        && let Some(&is_mut) = self.mutability_env.get(id)
                        && !is_mut
                    {
                        self.reporter.report(Diagnostic::error("Cannot mutate field of immutable variable")
                                    .with_span(*span)
                                    .with_code(ErrorCode::ImmutableAssignment)
                                    .with_hint("Declare this variable with 'var' instead of 'let' to make it mutable"));
                    }

                    let obj_ty = self.check_expr(object)?;
                    let mut field_is_mut = true;
                    if let Ty::Struct(id) | Ty::Class(id) = obj_ty {
                        let fields = if matches!(obj_ty, Ty::Class(_)) {
                            self.class_defs.get(&id)
                        } else {
                            self.struct_defs.get(&id)
                        };
                        if let Some(fields) = fields {
                            for ResolvedField {
                                name: fname,
                                is_mut,
                                ..
                            } in fields
                            {
                                if fname == member {
                                    field_is_mut = *is_mut;
                                    break;
                                }
                            }
                        }
                    }

                    if !field_is_mut {
                        let mut allowed = false;
                        if let Expr::Ident(_, name, _, _) = &**object
                            && name == "self"
                            && let Some(fn_name) = &self.current_fn_name
                            && (fn_name.ends_with("_init") || fn_name == "init")
                        {
                            allowed = true;
                        }

                        if !allowed {
                            self.reporter.report(Diagnostic::error(format!("Cannot reassign immutable field '{}'", member))
                                .with_span(*span)
                                .with_code(ErrorCode::ImmutableAssignment)
                                .with_hint("Declare this field with 'var' instead of 'let' to make it mutable"));
                        }
                    }
                }

                let prev_expected = self.current_expected_ty.take();
                self.current_expected_ty = Some(target_ty.clone());
                let val_ty_res = self.check_expr(value);
                self.current_expected_ty = prev_expected;

                let val_ty = val_ty_res?;
                let mut type_matches = target_ty == val_ty;
                if !type_matches {
                    if target_ty == Ty::Optional(Box::new(val_ty.clone())) {
                        type_matches = true;
                    } else if let (Ty::Optional(_), Ty::Optional(inner_val)) = (&target_ty, &val_ty)
                        && **inner_val == Ty::Void
                    {
                        type_matches = true;
                    }
                }

                if !type_matches {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Type mismatch in assignment: expected {}, got {}",
                            self.display_ty(&target_ty),
                            self.display_ty(&val_ty)
                        ))
                        .with_span(*span),
                    );
                    return Ok(target_ty); // Return target type to continue checking gracefully
                }
                if let Expr::Ident(id, _, _, _) = &**target {
                    if matches!(target_ty, Ty::Optional(_)) {
                        if !matches!(val_ty, Ty::Optional(_))
                            && !self.captured_vars.contains(id)
                        {
                            self.env_insert(*id, val_ty);
                        } else {
                            self.env_insert(*id, target_ty.clone());
                        }
                    }
                }
                Ok(target_ty)
            }
            Expr::CompoundAssign {
                target,
                op,
                value,
                span,
            } => self.check_compound_assign_expr(target, *op, value, *span),
            Expr::Match {
                subject,
                arms,
                span,
            } => self.check_match_expr(subject, arms, *span),
            Expr::Closure {
                params,
                return_type,
                body,
                captured_vars: _,
                span,
            } => {
                let expected_closure_ty = self.current_expected_ty.clone();
                let mut inferred_param_tys = None;
                if let Some(Ty::Closure(p_tys, _)) = &expected_closure_ty {
                    if p_tys.len() == params.len() {
                        inferred_param_tys = Some(p_tys.clone());
                    }
                }

                let mut param_tys = Vec::new();
                let outer_env = self.push_env_scope();
                for (i, param) in params.iter().enumerate() {
                    let ty = if let Some(t) = &param.ty {
                        self.resolve_type(t)?
                    } else if let Some(inferred) = &inferred_param_tys {
                        inferred[i].clone()
                    } else {
                        self.reporter.report(
                            pace_errors::Diagnostic::error(format!(
                                "Type of parameter `{}` cannot be inferred, please provide a type annotation",
                                param.name
                            ))
                            .with_span(param.span),
                        );
                        Ty::Int
                    };
                    param_tys.push(ty.clone());
                    self.env_insert(param.id, ty.clone());
                    self.local_types.insert(param.id, ty);
                }

                let ret_ty = match body {
                    pace_hir::ClosureBody::Expr(e) => {
                        let prev_expected = self.current_expected_ty.take();
                        if let Some(Ty::Closure(_, r_ty)) = &expected_closure_ty {
                            self.current_expected_ty = Some((**r_ty).clone());
                        }
                        let t = self.check_expr(e)?;
                        self.current_expected_ty = prev_expected;
                        t
                    }
                    pace_hir::ClosureBody::Block(b) => {
                        let prev_ret = self.current_return_ty.take();
                        let prev_inferring = self.is_inferring_return_ty;
                        let mut block_ret = Ty::Void;
                        if let Some(Ty::Closure(_, r_ty)) = &expected_closure_ty {
                            self.current_return_ty = Some((**r_ty).clone());
                            self.is_inferring_return_ty = false;
                        } else if let Some(t) = return_type {
                            if let Ok(r) = self.resolve_type(t) {
                                self.current_return_ty = Some(r);
                            }
                            self.is_inferring_return_ty = false;
                        } else {
                            self.is_inferring_return_ty = true;
                        }
                        self.check_block(b, None)?;

                        if let Some(inferred_ret) = self.current_return_ty.take() {
                            block_ret = inferred_ret;
                        }
                        self.current_return_ty = prev_ret;
                        self.is_inferring_return_ty = prev_inferring;

                        block_ret
                    }
                };

                let expected_ret = if let Some(t) = return_type {
                    self.resolve_type(t).unwrap_or(Ty::Void)
                } else {
                    ret_ty.clone()
                };

                if ret_ty != expected_ret && expected_ret != Ty::Void {
                    self.reporter.report(
                        pace_errors::Diagnostic::error(format!(
                            "Closure body returns {}, but is expected to return {}",
                            self.display_ty(&ret_ty),
                            self.display_ty(&expected_ret)
                        ))
                        .with_span(*span),
                    );
                }

                self.pop_env_scope(outer_env);

                Ok(Ty::Closure(param_tys, Box::new(expected_ret)))
            }
            Expr::Await(inner, span) => {
                if !self.in_async_context {
                    self.reporter.report(Diagnostic::error("`await` can only be used inside `async` functions or closures")
                        .with_span(*span));
                }
                let inner_ty = self.check_expr(inner)?;
                match inner_ty {
                    Ty::Future(t) => Ok(*t),
                    _ => {
                        self.reporter.report(Diagnostic::error(format!("`await` requires a Future type, found {}", self.display_ty(&inner_ty)))
                            .with_span(*span));
                        Ok(Ty::Void)
                    }
                }
            }
            Expr::Try(inner, span) => {
                let inner_ty = self.check_expr(inner)?;
                match inner_ty {
                    Ty::Result(ok_ty, err_ty) => {
                        if let Some(ref ret_ty) = self.current_return_ty {
                            if let Ty::Result(_, expected_err) = ret_ty {
                                if *err_ty != **expected_err {
                                    self.reporter.report(
                                        Diagnostic::error(format!(
                                            "Error type mismatch in '?' operator: cannot propagate error type '{}' from function returning error type '{}'",
                                            self.display_ty(&err_ty),
                                            self.display_ty(expected_err),
                                        ))
                                        .with_span(*span),
                                    );
                                    return Err("Error type mismatch in '?'".to_string());
                                }
                            } else {
                                self.reporter.report(
                                    Diagnostic::error(format!(
                                        "The '?' operator can only be used in a function that returns 'Result', but enclosing function returns '{}'",
                                        self.display_ty(ret_ty),
                                    ))
                                    .with_span(*span),
                                );
                                return Err("Cannot use '?' in non-Result function".to_string());
                            }
                        } else {
                            self.reporter.report(
                                Diagnostic::error(
                                    "The '?' operator can only be used inside a function",
                                )
                                .with_span(*span),
                            );
                            return Err("Cannot use '?' outside of a function".to_string());
                        }
                        Ok(*ok_ty)
                    }
                    Ty::Optional(inner_val) => {
                        if let Some(ref ret_ty) = self.current_return_ty {
                            if !matches!(ret_ty, Ty::Optional(_)) {
                                self.reporter.report(
                                    Diagnostic::error(format!(
                                        "The '?' operator on an optional type can only be used in a function that returns an optional, but enclosing function returns '{}'",
                                        self.display_ty(ret_ty),
                                    ))
                                    .with_span(*span),
                                );
                                return Err("Cannot use '?' on optional in non-optional function".to_string());
                            }
                        } else {
                            self.reporter.report(
                                Diagnostic::error(
                                    "The '?' operator can only be used inside a function",
                                )
                                .with_span(*span),
                            );
                            return Err("Cannot use '?' outside of a function".to_string());
                        }
                        Ok(*inner_val)
                    }
                    other => {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Cannot use '?' operator on type '{}'; expected 'Result' or optional type",
                                self.display_ty(&other),
                            ))
                            .with_span(*span),
                        );
                        Err("Invalid type for '?' operator".to_string())
                    }
                }
            }
            Expr::ListLiteral(elements, _span) => {
                let expected_elem = if let Some(Ty::List(inner)) = &self.current_expected_ty {
                    Some((**inner).clone())
                } else {
                    None
                };
                if elements.is_empty() {
                    if let Some(inner) = expected_elem {
                        return Ok(Ty::List(Box::new(inner)));
                    }
                    return Ok(Ty::List(Box::new(Ty::Int)));
                }

                let prev_exp = self.current_expected_ty.take();
                self.current_expected_ty = expected_elem.clone();
                let mut first_elem_ty = self.check_expr(&elements[0])?;
                self.current_expected_ty = prev_exp;

                for elem in &elements[1..] {
                    let prev_exp = self.current_expected_ty.take();
                    self.current_expected_ty = expected_elem.clone().or_else(|| Some(first_elem_ty.clone()));
                    let elem_ty = self.check_expr(elem)?;
                    self.current_expected_ty = prev_exp;
                    if let Some(unified) = self.unify_types(&first_elem_ty, &elem_ty) {
                        first_elem_ty = unified;
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "List elements must have consistent types: expected {}, found {}",
                                self.display_ty(&first_elem_ty),
                                self.display_ty(&elem_ty)
                            ))
                            .with_span(elem.span()),
                        );
                    }
                }
                if let Some(exp) = expected_elem
                    && self.is_assignable(&exp, &first_elem_ty)
                {
                    return Ok(Ty::List(Box::new(exp)));
                }
                Ok(Ty::List(Box::new(first_elem_ty)))
            }
            Expr::MapLiteral(entries, _span) => {
                let expected_kv = if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                    Some(((**k).clone(), (**v).clone()))
                } else {
                    None
                };
                if entries.is_empty() {
                    if let Some(Ty::Set(elem)) = &self.current_expected_ty {
                        self.validate_hashable_collection_key(elem, "Set")?;
                        return Ok(Ty::Set(elem.clone()));
                    }
                    if let Some((k, v)) = expected_kv {
                        return Ok(Ty::Map(Box::new(k), Box::new(v)));
                    }
                    return Ok(Ty::Map(Box::new(Ty::String), Box::new(Ty::Int)));
                }

                let prev_exp = self.current_expected_ty.take();
                self.current_expected_ty = expected_kv.as_ref().map(|(k, _)| k.clone());
                let first_k_ty = self.check_expr(&entries[0].0)?;
                self.current_expected_ty = expected_kv.as_ref().map(|(_, v)| v.clone());
                let mut first_v_ty = self.check_expr(&entries[0].1)?;
                self.current_expected_ty = prev_exp;

                for (k, v) in &entries[1..] {
                    let prev_exp = self.current_expected_ty.take();
                    self.current_expected_ty = expected_kv.as_ref().map(|(ek, _)| ek.clone());
                    let k_ty = self.check_expr(k)?;
                    self.current_expected_ty = expected_kv.as_ref().map(|(_, ev)| ev.clone());
                    let v_ty = self.check_expr(v)?;
                    self.current_expected_ty = prev_exp;
                    if k_ty != first_k_ty {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Map keys must have consistent types: expected {}, found {}",
                                self.display_ty(&first_k_ty),
                                self.display_ty(&k_ty)
                            ))
                            .with_span(k.span()),
                        );
                    }
                    if let Some(unified) = self.unify_types(&first_v_ty, &v_ty) {
                        first_v_ty = unified;
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Map values must have consistent types: expected {}, found {}",
                                self.display_ty(&first_v_ty),
                                self.display_ty(&v_ty)
                            ))
                            .with_span(v.span()),
                        );
                    }
                }
                if let Some((exp_k, exp_v)) = expected_kv
                    && self.is_assignable(&exp_k, &first_k_ty)
                    && self.is_assignable(&exp_v, &first_v_ty)
                {
                    self.validate_hashable_collection_key(&exp_k, "Map")?;
                    return Ok(Ty::Map(Box::new(exp_k), Box::new(exp_v)));
                }
                self.validate_hashable_collection_key(&first_k_ty, "Map")?;
                Ok(Ty::Map(Box::new(first_k_ty), Box::new(first_v_ty)))
            }
            Expr::SetLiteral(elements, _span) => {
                let expected_elem = if let Some(Ty::Set(inner)) = &self.current_expected_ty {
                    Some((**inner).clone())
                } else {
                    None
                };
                if elements.is_empty() {
                    if let Some(elem) = expected_elem {
                        self.validate_hashable_collection_key(&elem, "Set")?;
                        return Ok(Ty::Set(Box::new(elem)));
                    }
                    return Ok(Ty::Set(Box::new(Ty::Int)));
                }
                let prev_exp = self.current_expected_ty.take();
                self.current_expected_ty = expected_elem.clone();
                let mut first_ty = self.check_expr(&elements[0])?;
                self.current_expected_ty = prev_exp;
                for elem in &elements[1..] {
                    let prev_exp = self.current_expected_ty.take();
                    self.current_expected_ty = expected_elem.clone().or_else(|| Some(first_ty.clone()));
                    let elem_ty = self.check_expr(elem)?;
                    self.current_expected_ty = prev_exp;
                    if let Some(unified) = self.unify_types(&first_ty, &elem_ty) {
                        first_ty = unified;
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Set elements must have consistent types: expected {}, found {}",
                                self.display_ty(&first_ty),
                                self.display_ty(&elem_ty)
                            ))
                            .with_span(elem.span()),
                        );
                    }
                }
                let final_elem = if let Some(exp) = expected_elem
                    && self.is_assignable(&exp, &first_ty)
                {
                    exp
                } else {
                    first_ty
                };
                self.validate_hashable_collection_key(&final_elem, "Set")?;
                Ok(Ty::Set(Box::new(final_elem)))
            }
            Expr::ForceUnwrap(inner, span) => {
                let inner_ty = self.check_expr_un_narrowed(inner)?;
                match inner_ty {
                    Ty::Result(ok_ty, _) => Ok(*ok_ty),
                    Ty::Optional(inner_val) => Ok(*inner_val),
                    other => {
                        let msg = format!(
                            "Cannot force-unwrap non-optional/non-Result type '{}'",
                            self.display_ty(&other)
                        );
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        Err(msg)
                    }
                }
            }
            Expr::Catch {
                expr,
                err_binding,
                body,
                span,
            } => self.check_catch_expr(expr, err_binding.as_ref(), body, *span),
            Expr::Index { target, index, span } => {
                let target_ty = self.check_expr(target)?;
                self.check_index_on_ty(target_ty, index, *span)
            }
            Expr::OptionalIndex {
                target,
                index,
                span,
            } => {
                let target_ty = self.check_expr_un_narrowed(target)?;
                match target_ty {
                    Ty::Optional(inner) => {
                        let res_ty = self.check_index_on_ty(*inner, index, *span)?;
                        Ok(Self::wrap_optional(&res_ty))
                    }
                    other => {
                        let msg = format!(
                            "Left side of '?[' must be an optional type, found {}",
                            self.display_ty(&other)
                        );
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        Err(msg)
                    }
                }
            }
        }
    }

    fn check_compound_assign_expr(
        &mut self,
        target: &Expr,
        op: pace_ast::BinaryOp,
        value: &Expr,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let target_ty = self.check_expr(target)?;
        if let Expr::Ident(id, _, _, _) = target
            && let Some(&is_mut) = self.mutability_env.get(id)
            && !is_mut
        {
            self.reporter.report(
                Diagnostic::error("Cannot reassign immutable variable")
                    .with_span(span)
                    .with_code(ErrorCode::ImmutableAssignment)
                    .with_hint("Declare this variable with 'var' instead of 'let' to make it mutable"),
            );
        } else if let Expr::MemberAccess { object, member, .. } = target
            && let Expr::Ident(id, _, _, _) = &**object
            && let Some(&is_mut) = self.mutability_env.get(id)
            && !is_mut
        {
            self.reporter.report(
                Diagnostic::error(format!("Cannot mutate field '{}' of immutable variable", member))
                    .with_span(span)
                    .with_code(ErrorCode::ImmutableAssignment),
            );
        }

        let prev_exp = self.current_expected_ty.take();
        self.current_expected_ty = Some(target_ty.clone());
        let val_res = self.check_expr(value);
        self.current_expected_ty = prev_exp;
        let val_ty = val_res?;

        let valid = match op {
            pace_ast::BinaryOp::Add
            | pace_ast::BinaryOp::Sub
            | pace_ast::BinaryOp::Mul
            | pace_ast::BinaryOp::Div
            | pace_ast::BinaryOp::Mod => {
                (target_ty == Ty::Int && val_ty == Ty::Int)
                    || (target_ty == Ty::Float && val_ty == Ty::Float)
            }
            _ => false,
        };
        if !valid {
            let msg = format!(
                "Invalid compound assignment for types {} and {}",
                self.display_ty(&target_ty),
                self.display_ty(&val_ty)
            );
            self.reporter.report(Diagnostic::error(msg.clone()).with_span(span));
            return Err(msg);
        }
        Ok(target_ty)
    }

    fn check_expr_un_narrowed(&mut self, expr: &Expr) -> Result<Ty, String> {
        if let Expr::Ident(id, _, _, span) = expr
            && let Some(orig_ty) = self.local_types.get(id).cloned()
            && matches!(orig_ty, Ty::Optional(_))
        {
            let prev = self.env_insert(*id, orig_ty);
            let res = self.check_expr(expr);
            self.narrowed_ident_spans.remove(span);
            if let Some(p) = prev {
                self.env_insert(*id, p);
            }
            return res;
        }
        self.check_expr(expr)
    }

    fn extract_null_facts(&self, expr: &Expr) -> (Vec<pace_hir::HirId>, Vec<pace_hir::HirId>) {
        match expr {
            Expr::Unary {
                op: pace_ast::UnaryOp::Not,
                expr: inner,
                ..
            } => {
                let (t, f) = self.extract_null_facts(inner);
                (f, t)
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::NotEq,
                right,
                ..
            } => {
                if let Some(id) = self.null_cmp_ident(left, right) {
                    (vec![id], vec![])
                } else {
                    (vec![], vec![])
                }
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::EqEq,
                right,
                ..
            } => {
                if let Some(id) = self.null_cmp_ident(left, right) {
                    (vec![], vec![id])
                } else {
                    (vec![], vec![])
                }
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::And,
                right,
                ..
            } => {
                let (mut lt, _) = self.extract_null_facts(left);
                let (rt, _) = self.extract_null_facts(right);
                lt.extend(rt);
                (lt, vec![])
            }
            Expr::Binary {
                left,
                op: pace_ast::BinaryOp::Or,
                right,
                ..
            } => {
                let (_, mut lf) = self.extract_null_facts(left);
                let (_, rf) = self.extract_null_facts(right);
                lf.extend(rf);
                (vec![], lf)
            }
            _ => (vec![], vec![]),
        }
    }

    fn null_cmp_ident(&self, a: &Expr, b: &Expr) -> Option<pace_hir::HirId> {
        let candidate = match (a, b) {
            (Expr::Ident(id, _, _, _), Expr::Null(_))
            | (Expr::Null(_), Expr::Ident(id, _, _, _)) => *id,
            _ => return None,
        };
        if self.captured_vars.contains(&candidate)
            && self.mutability_env.get(&candidate).copied().unwrap_or(false)
        {
            return None;
        }
        if matches!(self.local_types.get(&candidate), Some(Ty::Optional(_))) {
            Some(candidate)
        } else {
            None
        }
    }

    fn narrow_ids(&mut self, ids: &[pace_hir::HirId]) {
        for id in ids {
            if self.captured_vars.contains(id)
                && self.mutability_env.get(id).copied().unwrap_or(false)
            {
                continue;
            }
            if let Some(Ty::Optional(inner)) = self.local_types.get(id).cloned() {
                self.env_insert(*id, *inner);
            }
        }
    }

    fn collect_mutated_vars_in_block(
        &self,
        block: &pace_hir::Block,
        out: &mut HashSet<pace_hir::HirId>,
    ) {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::ExprStmt(e, _)
                | pace_hir::Stmt::Return(Some(e), _)
                | pace_hir::Stmt::Let { value: Some(e), .. }
                | pace_hir::Stmt::Var { value: Some(e), .. } => {
                    self.collect_mutated_vars_in_expr(e, out);
                }
                _ => {}
            }
        }
    }

    fn collect_mutated_vars_in_expr(&self, expr: &Expr, out: &mut HashSet<pace_hir::HirId>) {
        match expr {
            Expr::Assign { target, value, .. }
            | Expr::CompoundAssign { target, value, .. } => {
                if let Expr::Ident(id, _, _, _) = &**target {
                    out.insert(*id);
                }
                self.collect_mutated_vars_in_expr(value, out);
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.collect_mutated_vars_in_expr(cond, out);
                self.collect_mutated_vars_in_block(then_block, out);
                if let Some(eb) = else_block {
                    self.collect_mutated_vars_in_block(eb, out);
                }
            }
            Expr::While { cond, body, .. } => {
                self.collect_mutated_vars_in_expr(cond, out);
                self.collect_mutated_vars_in_block(body, out);
            }
            Expr::Binary { left, right, .. } => {
                self.collect_mutated_vars_in_expr(left, out);
                self.collect_mutated_vars_in_expr(right, out);
            }
            Expr::Unary { expr: inner, .. }
            | Expr::Await(inner, _)
            | Expr::Try(inner, _)
            | Expr::ForceUnwrap(inner, _) => {
                self.collect_mutated_vars_in_expr(inner, out);
            }
            Expr::Catch { expr, body, .. } => {
                self.collect_mutated_vars_in_expr(expr, out);
                match body {
                    pace_hir::CatchBody::Expr(e) => self.collect_mutated_vars_in_expr(e, out),
                    pace_hir::CatchBody::Block(b) => self.collect_mutated_vars_in_block(b, out),
                }
            }
            Expr::Match { subject, arms, .. } => {
                self.collect_mutated_vars_in_expr(subject, out);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.collect_mutated_vars_in_expr(g, out);
                    }
                    match &arm.body {
                        pace_hir::MatchBody::Expr(e) => self.collect_mutated_vars_in_expr(e, out),
                        pace_hir::MatchBody::Block(b) => self.collect_mutated_vars_in_block(b, out),
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                self.collect_mutated_vars_in_expr(callee, out);
                for a in args {
                    self.collect_mutated_vars_in_expr(&a.expr, out);
                }
            }
            Expr::BuiltinCall(_, args, _)
            | Expr::ListLiteral(args, _)
            | Expr::SetLiteral(args, _) => {
                for a in args {
                    self.collect_mutated_vars_in_expr(a, out);
                }
            }
            _ => {}
        }
    }

    pub(super) fn collect_captured_vars_in_block(&mut self, block: &pace_hir::Block) {
        let mut declared = HashSet::new();
        self.scan_block_for_captures(block, &mut declared, false);
    }

    fn scan_block_for_captures(
        &mut self,
        block: &pace_hir::Block,
        declared_in_closure: &mut HashSet<pace_hir::HirId>,
        in_closure: bool,
    ) {
        for stmt in &block.statements {
            match stmt {
                pace_hir::Stmt::Let { id, value, .. }
                | pace_hir::Stmt::Var { id, value, .. } => {
                    if in_closure {
                        declared_in_closure.insert(*id);
                    }
                    if let Some(v) = value {
                        self.scan_expr_for_captures(v, declared_in_closure, in_closure);
                    }
                }
                pace_hir::Stmt::ExprStmt(e, _) | pace_hir::Stmt::Return(Some(e), _) => {
                    self.scan_expr_for_captures(e, declared_in_closure, in_closure);
                }
                _ => {}
            }
        }
    }

    fn scan_expr_for_captures(
        &mut self,
        expr: &Expr,
        declared_in_closure: &mut HashSet<pace_hir::HirId>,
        in_closure: bool,
    ) {
        match expr {
            Expr::Ident(id, _, _, _) if in_closure && !declared_in_closure.contains(id) => {
                self.captured_vars.insert(*id);
            }
            Expr::Closure { params, body, .. } => {
                let mut inner_declared = if in_closure {
                    declared_in_closure.clone()
                } else {
                    HashSet::new()
                };
                for p in params {
                    inner_declared.insert(p.id);
                }
                match body {
                    pace_hir::ClosureBody::Expr(e) => {
                        self.scan_expr_for_captures(e, &mut inner_declared, true);
                    }
                    pace_hir::ClosureBody::Block(b) => {
                        self.scan_block_for_captures(b, &mut inner_declared, true);
                    }
                }
            }
            Expr::Binary { left, right, .. } => {
                self.scan_expr_for_captures(left, declared_in_closure, in_closure);
                self.scan_expr_for_captures(right, declared_in_closure, in_closure);
            }
            Expr::Unary { expr: inner, .. }
            | Expr::Await(inner, _)
            | Expr::Try(inner, _)
            | Expr::ForceUnwrap(inner, _) => {
                self.scan_expr_for_captures(inner, declared_in_closure, in_closure);
            }
            Expr::Assign { target, value, .. } => {
                self.scan_expr_for_captures(target, declared_in_closure, in_closure);
                self.scan_expr_for_captures(value, declared_in_closure, in_closure);
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.scan_expr_for_captures(cond, declared_in_closure, in_closure);
                self.scan_block_for_captures(then_block, declared_in_closure, in_closure);
                if let Some(eb) = else_block {
                    self.scan_block_for_captures(eb, declared_in_closure, in_closure);
                }
            }
            Expr::While { cond, body, .. } => {
                self.scan_expr_for_captures(cond, declared_in_closure, in_closure);
                self.scan_block_for_captures(body, declared_in_closure, in_closure);
            }
            Expr::Catch { expr, body, .. } => {
                self.scan_expr_for_captures(expr, declared_in_closure, in_closure);
                match body {
                    pace_hir::CatchBody::Expr(e) => {
                        self.scan_expr_for_captures(e, declared_in_closure, in_closure)
                    }
                    pace_hir::CatchBody::Block(b) => {
                        self.scan_block_for_captures(b, declared_in_closure, in_closure)
                    }
                }
            }
            Expr::Match { subject, arms, .. } => {
                self.scan_expr_for_captures(subject, declared_in_closure, in_closure);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.scan_expr_for_captures(g, declared_in_closure, in_closure);
                    }
                    match &arm.body {
                        pace_hir::MatchBody::Expr(e) => {
                            self.scan_expr_for_captures(e, declared_in_closure, in_closure)
                        }
                        pace_hir::MatchBody::Block(b) => {
                            self.scan_block_for_captures(b, declared_in_closure, in_closure)
                        }
                    }
                }
            }
            Expr::Call { callee, args, .. } => {
                self.scan_expr_for_captures(callee, declared_in_closure, in_closure);
                for a in args {
                    self.scan_expr_for_captures(&a.expr, declared_in_closure, in_closure);
                }
            }
            Expr::BuiltinCall(_, args, _)
            | Expr::ListLiteral(args, _)
            | Expr::SetLiteral(args, _) => {
                for a in args {
                    self.scan_expr_for_captures(a, declared_in_closure, in_closure);
                }
            }
            Expr::MemberAccess { object, .. } | Expr::OptionalMemberAccess { object, .. } => {
                self.scan_expr_for_captures(object, declared_in_closure, in_closure);
            }
            Expr::Index { target, index, .. } | Expr::OptionalIndex { target, index, .. } => {
                self.scan_expr_for_captures(target, declared_in_closure, in_closure);
                self.scan_expr_for_captures(index, declared_in_closure, in_closure);
            }
            _ => {}
        }
    }

    fn check_match_expr(
        &mut self,
        subject: &Expr,
        arms: &[pace_hir::MatchArm],
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_exp = self.current_expected_ty.take();
        let subject_ty = self.check_expr(subject)?;
        self.current_expected_ty = prev_exp;

        let mut ret_ty: Option<Ty> = None;
        let mut has_catch_all = false;
        let mut covered_variants = HashSet::new();
        let mut covered_ok = false;
        let mut covered_err = false;
        let mut covered_null = false;
        let mut covered_some = false;
        let mut covered_true = false;
        let mut covered_false = false;

        let enum_variants = if let Ty::Enum(enum_id) = subject_ty {
            self.enum_defs.get(&enum_id).cloned()
        } else {
            None
        };

        for arm in arms {
            let mut arm_env = HashMap::new();
            let has_guard = arm.guard.is_some();
            self.check_match_pattern(
                &arm.pattern,
                &subject_ty,
                &enum_variants,
                has_guard,
                &mut arm_env,
                &mut has_catch_all,
                &mut covered_variants,
                &mut covered_ok,
                &mut covered_err,
                &mut covered_null,
                &mut covered_some,
                &mut covered_true,
                &mut covered_false,
            )?;

            let outer_env = self.push_env_scope();
            for (k, v) in arm_env {
                self.env_insert(k, v);
            }

            if let Some(guard) = &arm.guard {
                let guard_ty = self.check_expr(guard)?;
                if guard_ty != Ty::Bool {
                    let msg = format!(
                        "Match guard must be bool, found {}",
                        self.display_ty(&guard_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(guard.span()));
                    self.pop_env_scope(outer_env);
                    return Err(msg);
                }
            }

            let arm_ty = self.check_match_body(&arm.body)?;
            self.pop_env_scope(outer_env);

            if let Some(expected) = &ret_ty {
                if *expected != arm_ty {
                    if let Some(unified) = self.unify_types(expected, &arm_ty) {
                        ret_ty = Some(unified);
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Match arms have incompatible types: {} and {}",
                                self.display_ty(expected),
                                self.display_ty(&arm_ty)
                            ))
                            .with_span(arm.span)
                            .with_code(ErrorCode::TypeMismatch),
                        );
                    }
                }
            } else {
                ret_ty = Some(arm_ty);
            }
        }

        if !has_catch_all {
            match &subject_ty {
                Ty::Enum(_) => {
                    if let Some(variants) = &enum_variants {
                        let missing: Vec<String> = variants
                            .iter()
                            .filter(|v| !covered_variants.contains(&v.name))
                            .map(|v| v.name.to_string())
                            .collect();
                        if !missing.is_empty() {
                            let msg = format!(
                                "Non-exhaustive match: missing variant '{}'",
                                missing.join("', '")
                            );
                            self.reporter.report(
                                Diagnostic::error(&msg)
                                    .with_span(span)
                                    .with_hint("Handle all enum variants or add a '_ =>' catch-all arm"),
                            );
                            return Err(msg);
                        }
                    }
                }
                Ty::Result(_, _) => {
                    if !(covered_ok && covered_err) {
                        let msg = "Non-exhaustive match on Result: handle both 'ok(...)' and 'error(...)' or add '_ =>'".to_string();
                        self.reporter.report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Optional(_) => {
                    if !(covered_null && covered_some) {
                        let msg = "Non-exhaustive match on optional: handle both 'null' and value or add '_ =>'".to_string();
                        self.reporter.report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Bool => {
                    if !(covered_true && covered_false) {
                        let msg = "Non-exhaustive match on bool: handle both 'true' and 'false' or add '_ =>'".to_string();
                        self.reporter.report(Diagnostic::error(&msg).with_span(span));
                        return Err(msg);
                    }
                }
                Ty::Int | Ty::String => {
                    let msg = format!(
                        "Non-exhaustive match on {}: add a '_ =>' catch-all arm",
                        self.display_ty(&subject_ty)
                    );
                    self.reporter.report(Diagnostic::error(&msg).with_span(span));
                    return Err(msg);
                }
                _ => {}
            }
        }

        Ok(ret_ty.unwrap_or(Ty::Void))
    }

    #[allow(clippy::too_many_arguments)]
    fn check_match_pattern(
        &mut self,
        pattern: &pace_hir::Pattern,
        subject_ty: &Ty,
        enum_variants: &Option<Vec<pace_hir::EnumVariant>>,
        has_guard: bool,
        arm_env: &mut HashMap<pace_hir::HirId, Ty>,
        has_catch_all: &mut bool,
        covered_variants: &mut HashSet<pace_span::Symbol>,
        covered_ok: &mut bool,
        covered_err: &mut bool,
        covered_null: &mut bool,
        covered_some: &mut bool,
        covered_true: &mut bool,
        covered_false: &mut bool,
    ) -> Result<(), String> {
        match pattern {
            pace_hir::Pattern::CatchAll(_) => {
                if !has_guard {
                    *has_catch_all = true;
                }
            }
            pace_hir::Pattern::Or(pats, _) => {
                for p in pats {
                    self.check_match_pattern(
                        p,
                        subject_ty,
                        enum_variants,
                        has_guard,
                        arm_env,
                        has_catch_all,
                        covered_variants,
                        covered_ok,
                        covered_err,
                        covered_null,
                        covered_some,
                        covered_true,
                        covered_false,
                    )?;
                }
            }
            pace_hir::Pattern::Null(pspan) => {
                if !matches!(subject_ty, Ty::Optional(_)) {
                    let msg = format!(
                        "'null' pattern requires an optional type, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter.report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
                if !has_guard {
                    *covered_null = true;
                }
            }
            pace_hir::Pattern::BoolLiteral(b, pspan) => {
                if *subject_ty != Ty::Bool {
                    let msg = format!(
                        "Boolean pattern requires bool subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter.report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
                if !has_guard {
                    if *b {
                        *covered_true = true;
                    } else {
                        *covered_false = true;
                    }
                }
            }
            pace_hir::Pattern::IntLiteral(_, pspan) => {
                if *subject_ty != Ty::Int
                    && !matches!(subject_ty, Ty::Optional(inner) if matches!(&**inner, Ty::Int))
                {
                    let msg = format!(
                        "Integer pattern requires int subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter.report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
            }
            pace_hir::Pattern::StringLiteral(_, pspan) => {
                if *subject_ty != Ty::String {
                    let msg = format!(
                        "String pattern requires string subject, found {}",
                        self.display_ty(subject_ty)
                    );
                    self.reporter.report(Diagnostic::error(msg.clone()).with_span(*pspan));
                    return Err(msg);
                }
            }
            pace_hir::Pattern::Variant { name, fields, span } => {
                if let Ty::Result(ok_ty, err_ty) = subject_ty {
                    if name.as_str() == "ok" {
                        if let Some(fs) = fields
                            && fs.len() == 1
                        {
                            arm_env.insert(fs[0].0, (**ok_ty).clone());
                            self.local_types.insert(fs[0].0, (**ok_ty).clone());
                            self.initialized_bindings.insert(fs[0].0);
                        }
                        if !has_guard {
                            *covered_ok = true;
                        }
                    } else if name.as_str() == "error" {
                        if let Some(fs) = fields
                            && fs.len() == 1
                        {
                            arm_env.insert(fs[0].0, (**err_ty).clone());
                            self.local_types.insert(fs[0].0, (**err_ty).clone());
                            self.initialized_bindings.insert(fs[0].0);
                        }
                        if !has_guard {
                            *covered_err = true;
                        }
                    } else {
                        let msg = format!("Unknown Result pattern '{}', expected 'ok' or 'error'", name);
                        self.reporter.report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                } else {
                    if !has_guard {
                        covered_variants.insert(*name);
                    }
                    if let Some(variants) = enum_variants
                        && let Some(v) = variants.iter().find(|v| v.name == *name)
                        && let Some(vfields) = &v.fields
                        && let Some(pfields) = fields
                        && vfields.len() == pfields.len()
                    {
                        for (i, (pf_id, _, _)) in pfields.iter().enumerate() {
                            let fty = self.resolve_type(&vfields[i].1)?;
                            arm_env.insert(*pf_id, fty.clone());
                            self.local_types.insert(*pf_id, fty);
                        }
                    }
                }
            }
            pace_hir::Pattern::Ident(id, name, _) => {
                if let Some(variants) = enum_variants
                    && variants.iter().any(|v| v.name == *name)
                {
                    if !has_guard {
                        covered_variants.insert(*name);
                    }
                } else if let Ty::Optional(inner) = subject_ty {
                    arm_env.insert(*id, (**inner).clone());
                    self.local_types.insert(*id, (**inner).clone());
                    self.initialized_bindings.insert(*id);
                    if !has_guard {
                        *covered_some = true;
                    }
                } else {
                    arm_env.insert(*id, subject_ty.clone());
                    self.local_types.insert(*id, subject_ty.clone());
                    self.initialized_bindings.insert(*id);
                    if !has_guard {
                        *has_catch_all = true;
                    }
                }
            }
        }
        Ok(())
    }

    fn check_match_body(&mut self, body: &pace_hir::MatchBody) -> Result<Ty, String> {
        match body {
            pace_hir::MatchBody::Expr(e) => self.check_expr(e),
            pace_hir::MatchBody::Block(block) => {
                if block.statements.is_empty() {
                    return Ok(Ty::Void);
                }
                let outer_env = self.push_env_scope();
                let last_idx = block.statements.len() - 1;
                for stmt in &block.statements[..last_idx] {
                    self.check_stmt(stmt, None)?;
                }
                let res = match &block.statements[last_idx] {
                    pace_hir::Stmt::ExprStmt(tail_expr, _) => self.check_expr(tail_expr),
                    last_stmt => {
                        self.check_stmt(last_stmt, None)?;
                        if self.block_always_diverges(block) {
                            Ok(Ty::Never)
                        } else {
                            Ok(Ty::Void)
                        }
                    }
                };
                self.pop_env_scope(outer_env);
                res
            }
        }
    }

    fn check_catch_expr(
        &mut self,
        expr: &Expr,
        err_binding: Option<&(pace_hir::HirId, pace_span::Symbol, pace_span::Span)>,
        body: &pace_hir::CatchBody,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_expected = self.current_expected_ty.take();
        let target_ty = self.check_expr_un_narrowed(expr)?;
        self.current_expected_ty = prev_expected;

        let (ok_ty, err_ty, is_optional) = match target_ty {
            Ty::Result(ok, err) => (*ok, Some(*err), false),
            Ty::Optional(inner) => (*inner, None, true),
            other => {
                let msg = format!(
                    "'catch' requires a Result<T, E> or optional T? value, found {}",
                    self.display_ty(&other)
                );
                self.reporter.report(Diagnostic::error(msg.clone()).with_span(span));
                return Err(msg);
            }
        };

        if is_optional && let Some((_, err_name, err_span)) = err_binding {
            let msg = format!(
                "Cannot bind error variable '{}' in 'catch' on optional '{}'; omit the binding and use 'catch {{ ... }}' or 'catch => ...'",
                err_name,
                self.display_ty(&Ty::Optional(Box::new(ok_ty)))
            );
            self.reporter.report(Diagnostic::error(msg.clone()).with_span(*err_span));
            return Err(msg);
        }

        let outer_env = self.push_env_scope();
        if let (Some((err_id, err_name, err_span)), Some(ety)) = (err_binding, err_ty) {
            self.env_insert(*err_id, ety.clone());
            self.local_types.insert(*err_id, ety.clone());
            self.mutability_env.insert(*err_id, false);
            self.initialized_bindings.insert(*err_id);
            self.declared_bindings
                .push((*err_id, err_name.to_string(), *err_span));
            self.inlay_hints
                .push((*err_span, format!(": {}", self.display_ty(&ety))));
        }

        let result = match body {
            pace_hir::CatchBody::Expr(fallback) => {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(ok_ty.clone());
                let fb_res = self.check_expr(fallback);
                self.current_expected_ty = prev;
                let fb_ty = fb_res?;
                if fb_ty == Ty::Never {
                    Ok(ok_ty)
                } else if let Some(unified) = self.unify_types(&ok_ty, &fb_ty) {
                    Ok(unified)
                } else {
                    let msg = format!(
                        "Type mismatch in 'catch' fallback: expected {}, found {}",
                        self.display_ty(&ok_ty),
                        self.display_ty(&fb_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(fallback.span()));
                    Err(msg)
                }
            }
            pace_hir::CatchBody::Block(block) => self.check_catch_block(block, &ok_ty, span),
        };

        self.pop_env_scope(outer_env);
        result
    }

    fn check_catch_block(
        &mut self,
        block: &pace_hir::Block,
        ok_ty: &Ty,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        if block.statements.is_empty() {
            if *ok_ty == Ty::Void {
                return Ok(Ty::Void);
            }
            let msg = format!(
                "'catch' block must either diverge ('return', 'break', 'continue', 'panic') or end with an expression of type {}",
                self.display_ty(ok_ty)
            );
            self.reporter.report(Diagnostic::error(msg.clone()).with_span(span));
            return Err(msg);
        }

        let last_idx = block.statements.len() - 1;
        for stmt in &block.statements[..last_idx] {
            self.check_stmt(stmt, None)?;
        }

        match &block.statements[last_idx] {
            pace_hir::Stmt::ExprStmt(tail_expr, tail_span) => {
                let prev = self.current_expected_ty.take();
                self.current_expected_ty = Some(ok_ty.clone());
                let tail_res = self.check_expr(tail_expr);
                self.current_expected_ty = prev;
                let tail_ty = tail_res?;
                if tail_ty == Ty::Never || (*ok_ty == Ty::Void && self.expr_always_diverges(tail_expr)) {
                    Ok(ok_ty.clone())
                } else if let Some(unified) = self.unify_types(ok_ty, &tail_ty) {
                    Ok(unified)
                } else {
                    let msg = format!(
                        "Type mismatch in 'catch' block: expected {}, found {}",
                        self.display_ty(ok_ty),
                        self.display_ty(&tail_ty)
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(*tail_span));
                    Err(msg)
                }
            }
            last_stmt => {
                self.check_stmt(last_stmt, None)?;
                if self.block_always_diverges(block) || *ok_ty == Ty::Void {
                    Ok(ok_ty.clone())
                } else {
                    let msg = format!(
                        "'catch' block must either diverge ('return', 'break', 'continue', 'panic') or end with an expression of type {}",
                        self.display_ty(ok_ty)
                    );
                    self.reporter.report(Diagnostic::error(msg.clone()).with_span(span));
                    Err(msg)
                }
            }
        }
    }

    fn resolve_callee_param_names(&self, callee: &Expr) -> (String, Option<Vec<String>>) {
        match callee {
            Expr::Ident(id, name, _, _) => {
                if let Some(mangled) = self.resolved_global_names.get(id)
                    && let Some(p_names) = self.fn_param_names.get(mangled)
                {
                    return (mangled.clone(), Some(p_names.clone()));
                }
                (name.to_string(), self.fn_param_names.get(&name.to_string()).cloned())
            }
            Expr::MemberAccess { object, member, .. }
            | Expr::OptionalMemberAccess { object, member, .. } => {
                if let Expr::Ident(id, _, _, _) = &**object {
                    if let Some(mangled) = self.resolved_global_names.get(id) {
                        let key = format!("{}_{}", mangled, member);
                        if let Some(p_names) = self.fn_param_names.get(&key) {
                            return (key, Some(p_names.clone()));
                        }
                    }
                    if let Some(ty) = self.env.get(id).or_else(|| self.local_types.get(id)) {
                        let base_ty = match ty {
                            Ty::Optional(inner) => inner.as_ref(),
                            other => other,
                        };
                        if let Some(nid) = match base_ty {
                            Ty::Struct(i) | Ty::Class(i) | Ty::Actor(i) => Some(*i),
                            _ => None,
                        } {
                            let mut curr = Some(nid);
                            while let Some(cid) = curr {
                                for (tname, &(tid, _)) in &self.named_types {
                                    if tid == cid {
                                        let key = format!("{}_{}", tname, member);
                                        if let Some(p_names) = self.fn_param_names.get(&key) {
                                            return (key, Some(p_names.clone()));
                                        }
                                    }
                                }
                                curr = self.class_parents.get(&cid).copied();
                            }
                        }
                    }
                }
                (member.to_string(), None)
            }
            _ => ("call".to_string(), None),
        }
    }

    fn check_named_or_positional_args(
        &mut self,
        args: &[pace_hir::HirCallArg],
        param_tys: &[Ty],
        param_names: Option<&[String]>,
        callee_name: &str,
        span: pace_span::Span,
    ) -> Result<(), String> {
        let has_named = args.iter().any(|a| a.label.is_some());
        if !has_named {
            if args.len() != param_tys.len() {
                let msg = format!(
                    "{} takes {} arguments, got {}",
                    callee_name,
                    param_tys.len(),
                    args.len()
                );
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::ArityMismatch),
                );
                return Err(msg);
            }
            for (i, pace_hir::HirCallArg { expr: fexpr, .. }) in args.iter().enumerate() {
                let prev_expected = self.current_expected_ty.take();
                self.current_expected_ty = Some(param_tys[i].clone());
                let fty = self.check_expr(fexpr)?;
                self.current_expected_ty = prev_expected;
                if !self.is_assignable(&param_tys[i], &fty) {
                    let msg = format!(
                        "Argument {} expects type {}, got {}",
                        i,
                        self.display_ty(&param_tys[i]),
                        self.display_ty(&fty)
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::TypeMismatch),
                    );
                    return Err(msg);
                }
            }
            return Ok(());
        }

        let names = match param_names {
            Some(ns) if ns.len() == param_tys.len() => ns,
            _ => {
                let msg = format!("Named arguments are not supported for '{}'", callee_name);
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::InvalidArguments),
                );
                return Err(msg);
            }
        };

        let mut filled = vec![false; param_tys.len()];
        let mut seen_named = false;
        let mut pos_idx = 0usize;

        for pace_hir::HirCallArg { label, expr: fexpr } in args {
            let slot = if let Some(lbl) = label {
                seen_named = true;
                let Some(idx) = names.iter().position(|n| n == lbl) else {
                    let msg = format!("Unknown parameter '{}' in call to '{}'", lbl, callee_name);
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::UnknownField),
                    );
                    return Err(msg);
                };
                if filled[idx] {
                    let msg = format!("Duplicate argument for parameter '{}' in call to '{}'", lbl, callee_name);
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::InvalidArguments),
                    );
                    return Err(msg);
                }
                idx
            } else {
                if seen_named {
                    let msg = "Positional argument cannot follow a named argument".to_string();
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::InvalidArguments),
                    );
                    return Err(msg);
                }
                let idx = pos_idx;
                pos_idx += 1;
                if idx >= param_tys.len() {
                    let msg = format!(
                        "{} takes at most {} arguments, got {}",
                        callee_name,
                        param_tys.len(),
                        args.len()
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::ArityMismatch),
                    );
                    return Err(msg);
                }
                idx
            };

            filled[slot] = true;
            let prev_expected = self.current_expected_ty.take();
            self.current_expected_ty = Some(param_tys[slot].clone());
            let fty = self.check_expr(fexpr)?;
            self.current_expected_ty = prev_expected;
            if !self.is_assignable(&param_tys[slot], &fty) {
                let msg = format!(
                    "Parameter '{}' expects type {}, got {}",
                    names[slot],
                    self.display_ty(&param_tys[slot]),
                    self.display_ty(&fty)
                );
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::TypeMismatch),
                );
                return Err(msg);
            }
        }

        for (i, is_filled) in filled.iter().enumerate() {
            if !is_filled && !matches!(param_tys[i], Ty::Optional(_)) {
                let msg = format!(
                    "Missing required parameter '{}' in call to '{}'",
                    names[i], callee_name
                );
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::MissingFields),
                );
                return Err(msg);
            }
        }
        Ok(())
    }

    fn check_index_on_ty(
        &mut self,
        target_ty: Ty,
        index: &Expr,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_exp = self.current_expected_ty.take();
        let index_ty = match &target_ty {
            Ty::List(_) => {
                self.current_expected_ty = Some(Ty::Int);
                let ty = self.check_expr(index)?;
                self.current_expected_ty = prev_exp;
                ty
            }
            Ty::Map(k, _) => {
                self.current_expected_ty = Some((**k).clone());
                let ty = self.check_expr(index)?;
                self.current_expected_ty = prev_exp;
                ty
            }
            _ => {
                self.current_expected_ty = prev_exp;
                self.check_expr(index)?
            }
        };

        match target_ty {
            Ty::List(elem) => {
                if index_ty != Ty::Int {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "List index must be int, got {}",
                            self.display_ty(&index_ty)
                        ))
                        .with_span(index.span()),
                    );
                }
                Ok(*elem)
            }
            Ty::Map(k, v) => {
                if index_ty != *k {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Map key must be {}, got {}",
                            self.display_ty(&k),
                            self.display_ty(&index_ty)
                        ))
                        .with_span(index.span()),
                    );
                }
                Ok(Self::wrap_optional(&v))
            }
            other => {
                self.reporter.report(
                    Diagnostic::error(format!(
                        "Cannot index into type '{}'",
                        self.display_ty(&other)
                    ))
                    .with_span(span),
                );
                Err(format!(
                    "Cannot index into type '{}'",
                    self.display_ty(&other)
                ))
            }
        }
    }

    fn check_member_on_ty(
        &mut self,
        obj_ty: Ty,
        member: &pace_span::Symbol,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        match obj_ty {
            Ty::Struct(hir_id) => {
                let mut struct_name = "";
                for (name, &(nid, _)) in &self.named_types {
                    if nid == hir_id {
                        struct_name = name;
                        break;
                    }
                }

                let fields = self
                    .struct_defs
                    .get(&hir_id)
                    .ok_or("Struct definition not found")?;
                for ResolvedField {
                    name: fname,
                    ty: fty,
                    is_private,
                    ..
                } in fields
                {
                    if fname == member {
                        if *is_private {
                            let mut can_access = false;
                            if let Some(current_fn) = &self.current_fn_name
                                && current_fn.starts_with(&format!("{}_", struct_name))
                            {
                                can_access = true;
                            }
                            if !can_access {
                                return Err(format!(
                                    "Field '{}' of '{}' is private",
                                    member, struct_name
                                ));
                            }
                        }
                        self.used_bindings_by_name.insert(fname.clone());
                        return Ok(fty.clone());
                    }
                }

                if let Some(sfty) = self
                    .static_fields_env
                    .get(&format!("{}_{}", struct_name, member))
                {
                    return Ok(sfty.clone());
                }

                let method_name = format!("{}_{}", struct_name, member);
                if let Some(mty) = self.methods_env.get(&method_name) {
                    self.used_bindings_by_name.insert(method_name.clone());
                    let short_struct = struct_name.split('_').next_back().unwrap_or(struct_name);
                    self.used_bindings_by_name
                        .insert(format!("{}_{}", short_struct, member));
                    if let Some(def_span) = self.global_spans.get(&method_name) {
                        self.definition_info.insert(span, *def_span);
                    }
                    return Ok(mty.clone());
                }

                Err(format!("Struct has no member '{}'", member))
            }
            Ty::Class(hir_id) | Ty::Actor(hir_id) => {
                let is_actor = matches!(obj_ty, Ty::Actor(_));
                let mut class_name = "";
                for (name, &(nid, _)) in &self.named_types {
                    if nid == hir_id {
                        class_name = name;
                        break;
                    }
                }

                let fields = self
                    .class_defs
                    .get(&hir_id)
                    .ok_or("Class/Actor definition not found")?;
                for ResolvedField {
                    name: fname,
                    ty: fty,
                    is_private,
                    ..
                } in fields
                {
                    if fname == member {
                        if *is_private || is_actor {
                            let mut can_access = false;
                            if let Some(current_fn) = &self.current_fn_name
                                && current_fn.starts_with(&format!("{}_", class_name))
                            {
                                can_access = true;
                            }
                            if !can_access {
                                return Err(format!(
                                    "Field '{}' of '{}' is private",
                                    member, class_name
                                ));
                            }
                        }
                        self.used_bindings_by_name.insert(fname.clone());
                        return Ok(fty.clone());
                    }
                }

                if let Some(sfty) = self
                    .static_fields_env
                    .get(&format!("{}_{}", class_name, member))
                {
                    return Ok(sfty.clone());
                }

                let mut curr_class_id = Some(hir_id);
                while let Some(cid) = curr_class_id {
                    let mut cname = "";
                    for (name, &(nid, _)) in &self.named_types {
                        if nid == cid {
                            cname = name;
                            break;
                        }
                    }
                    let method_name = format!("{}_{}", cname, member);
                    if let Some(mty) = self.methods_env.get(&method_name) {
                        self.used_bindings_by_name.insert(method_name.clone());
                        let short_class = cname.split('_').next_back().unwrap_or(cname);
                        self.used_bindings_by_name
                            .insert(format!("{}_{}", short_class, member));
                        if let Some(def_span) = self.global_spans.get(&method_name) {
                            self.definition_info.insert(span, *def_span);
                        }
                        return Ok(mty.clone());
                    }
                    curr_class_id = self.class_parents.get(&cid).copied();
                }

                Err(format!("Class/Actor has no member '{}'", member))
            }
            Ty::Enum(hir_id) => {
                let variants = self
                    .enum_defs
                    .get(&hir_id)
                    .ok_or("Enum definition not found")?
                    .clone();
                for v in variants {
                    if &v.name == member {
                        if let Some(fields) = &v.fields {
                            let mut param_tys = Vec::new();
                            for (_, fty) in fields {
                                param_tys.push(self.resolve_type(fty)?);
                            }
                            return Ok(Ty::Function(param_tys, Box::new(Ty::Enum(hir_id))));
                        } else {
                            return Ok(Ty::Enum(hir_id));
                        }
                    }
                }
                Err(format!("Enum has no variant '{}'", member))
            }
            Ty::List(elem) => match member.as_str() {
                "__iter" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "first" | "last" => Ok(Self::wrap_optional(elem.as_ref())),
                "push" | "add" => Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Void))),
                "pop" => Ok(Ty::Function(
                    vec![],
                    Box::new(Self::wrap_optional(elem.as_ref())),
                )),
                "get" => Ok(Ty::Function(
                    vec![Ty::Int],
                    Box::new(Self::wrap_optional(elem.as_ref())),
                )),
                "set" => Ok(Ty::Function(
                    vec![Ty::Int, *elem.clone()],
                    Box::new(Ty::Void),
                )),
                "insert" => Ok(Ty::Function(
                    vec![Ty::Int, *elem.clone()],
                    Box::new(Ty::Void),
                )),
                "removeAt" => Ok(Ty::Function(vec![Ty::Int], elem.clone())),
                "contains" => {
                    self.validate_list_comparable_elem(elem.as_ref(), "contains")?;
                    Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Bool)))
                }
                "indexOf" => {
                    self.validate_list_comparable_elem(elem.as_ref(), "indexOf")?;
                    Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Int)))
                }
                "slice" => Ok(Ty::Function(
                    vec![Ty::Int, Ty::Int],
                    Box::new(Ty::List(elem.clone())),
                )),
                "reversed" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                "join" => {
                    if matches!(elem.as_ref(), Ty::String) {
                        Ok(Ty::Function(vec![Ty::String], Box::new(Ty::String)))
                    } else {
                        Err(format!(
                            "List.join() requires List<string>, found List<{}>",
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                "forEach" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Void))],
                    Box::new(Ty::Void),
                )),
                "filter" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                    Box::new(Ty::List(elem.clone())),
                )),
                "find" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                    Box::new(Ty::Optional(elem.clone())),
                )),
                "any" | "every" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                    Box::new(Ty::Bool),
                )),
                _ => Err(format!("List has no member '{}'", member)),
            },
            Ty::Map(k, v) => match member.as_str() {
                "__iter" => Ok(Ty::Function(vec![], Box::new(Ty::List(k.clone())))),
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "set" => Ok(Ty::Function(
                    vec![*k.clone(), *v.clone()],
                    Box::new(Ty::Void),
                )),
                "get" => Ok(Ty::Function(
                    vec![*k.clone()],
                    Box::new(Self::wrap_optional(v.as_ref())),
                )),
                "getOrDefault" => Ok(Ty::Function(vec![*k.clone(), *v.clone()], v.clone())),
                "has" | "containsKey" => Ok(Ty::Function(vec![*k.clone()], Box::new(Ty::Bool))),
                "remove" => Ok(Ty::Function(
                    vec![*k.clone()],
                    Box::new(Self::wrap_optional(v.as_ref())),
                )),
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                "keys" => Ok(Ty::Function(vec![], Box::new(Ty::List(k.clone())))),
                "values" => Ok(Ty::Function(vec![], Box::new(Ty::List(v.clone())))),
                "forEach" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*k.clone(), *v.clone()], Box::new(Ty::Void))],
                    Box::new(Ty::Void),
                )),
                _ => Err(format!("Map has no member '{}'", member)),
            },
            Ty::Set(elem) => {
                let set_ty = Ty::Set(elem.clone());
                match member.as_str() {
                    "__iter" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                    "len" => Ok(Ty::Int),
                    "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                    "add" => Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Bool))),
                    "has" | "contains" => Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Bool))),
                    "remove" => Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Bool))),
                    "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                    "toList" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                    "union" | "intersection" | "difference" => {
                        Ok(Ty::Function(vec![set_ty.clone()], Box::new(set_ty)))
                    }
                    _ => Err(format!("Set has no member '{}'", member)),
                }
            }
            Ty::String => match member.as_str() {
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "contains" | "startsWith" | "endsWith" => {
                    Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Bool)))
                }
                "indexOf" => Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Int))),
                "trim" | "toLower" | "toUpper" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                "slice" => Ok(Ty::Function(vec![Ty::Int, Ty::Int], Box::new(Ty::String))),
                "replace" => Ok(Ty::Function(
                    vec![Ty::String, Ty::String],
                    Box::new(Ty::String),
                )),
                "split" => Ok(Ty::Function(
                    vec![Ty::String],
                    Box::new(Ty::List(Box::new(Ty::String))),
                )),
                "toInt" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))),
                )),
                "toFloat" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))),
                )),
                "charAt" => Ok(Ty::Function(
                    vec![Ty::Int],
                    Box::new(Ty::Optional(Box::new(Ty::String))),
                )),
                "chars" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::List(Box::new(Ty::String))),
                )),
                _ => Err(format!("string has no member '{}'", member)),
            },
            Ty::StringBuilder => match member.as_str() {
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "append" => Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Void))),
                "toString" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                _ => Err(format!("StringBuilder has no member '{}'", member)),
            },
            Ty::Result(ok_ty, _) => match member.as_str() {
                "isOk" | "isError" => Ok(Ty::Function(vec![], Box::new(Ty::Bool))),
                "toOptional" => Ok(Ty::Function(
                    vec![],
                    Box::new(Self::wrap_optional(ok_ty.as_ref())),
                )),
                _ => Err(format!("Result has no member '{}'", member)),
            },
            _ => Err(format!(
                "Cannot access member '{}' on type {}",
                member,
                self.display_ty(&obj_ty)
            )),
        }
    }
}

fn infer_generic_args_from_param(
    param_ty: &pace_ast::Type,
    arg_ty: &Ty,
    generic_params: &[(pace_span::Symbol, Vec<pace_ast::Type>, Option<pace_ast::Type>)],
    named_types: &std::collections::HashMap<String, (pace_hir::HirId, u8)>,
    inferred: &mut std::collections::HashMap<String, Ty>,
) {
    match (param_ty, arg_ty) {
        (pace_ast::Type::Named(ident), _)
            if generic_params.iter().any(|(p, _, _)| p == &ident.name) =>
        {
            inferred
                .entry(ident.name.to_string())
                .or_insert_with(|| arg_ty.clone());
        }
        (pace_ast::Type::Optional(inner_p, _), Ty::Optional(inner_a)) => {
            infer_generic_args_from_param(inner_p, inner_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Result(ok_a, err_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Result")
                && args_p.len() == 2 =>
        {
            infer_generic_args_from_param(&args_p[0], ok_a, generic_params, named_types, inferred);
            infer_generic_args_from_param(&args_p[1], err_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::List(elem_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "List")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(&args_p[0], elem_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Set(elem_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Set")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(&args_p[0], elem_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Map(k_a, v_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Map")
                && args_p.len() == 2 =>
        {
            infer_generic_args_from_param(&args_p[0], k_a, generic_params, named_types, inferred);
            infer_generic_args_from_param(&args_p[1], v_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Future(inner_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Future")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(&args_p[0], inner_a, generic_params, named_types, inferred);
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Optional(inner_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Option")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(&args_p[0], inner_a, generic_params, named_types, inferred);
        }
        (
            pace_ast::Type::Closure(params_p, ret_p, _),
            Ty::Closure(params_a, ret_a) | Ty::Function(params_a, ret_a),
        ) if params_p.len() == params_a.len() => {
            for (pp, pa) in params_p.iter().zip(params_a.iter()) {
                infer_generic_args_from_param(pp, pa, generic_params, named_types, inferred);
            }
            infer_generic_args_from_param(ret_p, ret_a, generic_params, named_types, inferred);
        }
        _ => {
            let _ = named_types;
        }
    }
}

fn ty_to_ast_type(
    ty: &Ty,
    named_types: &std::collections::HashMap<String, (pace_hir::HirId, u8)>,
    span: pace_span::Span,
) -> Option<pace_ast::Type> {
    let named = |s: &str| {
        pace_ast::Type::Named(pace_ast::Ident {
            name: pace_span::intern(s),
            span,
        })
    };
    match ty {
        Ty::Int => Some(named("int")),
        Ty::Float => Some(named("float")),
        Ty::String => Some(named("string")),
        Ty::Bool => Some(named("bool")),
        Ty::Void => Some(named("Unit")),
        Ty::Never => Some(named("Never")),
        Ty::StringBuilder => Some(named("StringBuilder")),
        Ty::Optional(inner) => Some(pace_ast::Type::Optional(
            Box::new(ty_to_ast_type(inner, named_types, span)?),
            span,
        )),
        Ty::List(elem) => Some(pace_ast::Type::Generic(
            Box::new(named("List")),
            vec![ty_to_ast_type(elem, named_types, span)?],
            span,
        )),
        Ty::Set(elem) => Some(pace_ast::Type::Generic(
            Box::new(named("Set")),
            vec![ty_to_ast_type(elem, named_types, span)?],
            span,
        )),
        Ty::Future(inner) => Some(pace_ast::Type::Generic(
            Box::new(named("Future")),
            vec![ty_to_ast_type(inner, named_types, span)?],
            span,
        )),
        Ty::Map(k, v) => Some(pace_ast::Type::Generic(
            Box::new(named("Map")),
            vec![
                ty_to_ast_type(k, named_types, span)?,
                ty_to_ast_type(v, named_types, span)?,
            ],
            span,
        )),
        Ty::Result(ok, err) => Some(pace_ast::Type::Generic(
            Box::new(named("Result")),
            vec![
                ty_to_ast_type(ok, named_types, span)?,
                ty_to_ast_type(err, named_types, span)?,
            ],
            span,
        )),
        Ty::Struct(id) | Ty::Class(id) | Ty::Enum(id) | Ty::Actor(id) => named_types
            .iter()
            .find(|(_, (tid, _))| tid == id)
            .map(|(name, _)| named(name)),
        Ty::Closure(params, ret) | Ty::Function(params, ret) => {
            let p: Option<Vec<_>> = params
                .iter()
                .map(|pt| ty_to_ast_type(pt, named_types, span))
                .collect();
            Some(pace_ast::Type::Closure(
                p?,
                Box::new(ty_to_ast_type(ret, named_types, span)?),
                span,
            ))
        }
    }
}
