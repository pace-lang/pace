mod calls;
mod control_flow;
mod members;
mod narrowing;

use super::ResolvedField;
use pace_hir::Expr;
use std::collections::HashSet;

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
        match &res {
            Ok(ty) => {
                let span = expr.span();
                if !self.hover_info.contains_key(&span) {
                    let display = self.display_ty(ty);
                    self.hover_info.insert(span, display);
                }
            }
            Err(msg) => {
                if !self.reporter.has_errors() {
                    let code = if msg.starts_with("Unknown type:") {
                        ErrorCode::UndefinedType
                    } else if msg.contains("has no member")
                        || msg.contains("has no variant")
                        || msg.contains("is private")
                    {
                        ErrorCode::UnknownField
                    } else if (msg.contains("expects") || msg.contains("takes"))
                        && msg.contains("argument")
                    {
                        ErrorCode::ArityMismatch
                    } else {
                        ErrorCode::TypeMismatch
                    };
                    self.report_err(msg.clone(), expr.span(), code);
                }
            }
        }
        res
    }

    fn check_expr_inner(&mut self, expr: &Expr) -> Result<Ty, String> {
        match expr {
            Expr::IntLiteral(..) => Ok(Ty::Int),
            Expr::FloatLiteral(..) => Ok(Ty::Float),
            Expr::BoolLiteral(..) => Ok(Ty::Bool),
            Expr::StringLiteral(..) => Ok(Ty::String),
            Expr::BytesLiteral(..) => Ok(Ty::Bytes),
            Expr::InterpolatedString(exprs, _) => {
                for expr in exprs {
                    self.check_expr(expr)?;
                }
                Ok(Ty::String)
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
                        if let Some(mangled) = scope.visible_symbols.get(&name.to_string()) {
                            let mangled = mangled.clone();
                            self.mark_import_symbol_used(curr, name.as_str());
                            mangled
                        } else {
                            name.to_string()
                        }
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
                    if let Some((_, _, decl_span)) = self
                        .declared_bindings
                        .iter()
                        .find(|(d_id, _, _)| d_id == id)
                    {
                        self.definition_info.insert(*span, *decl_span);
                    }
                    if let Some(orig_ty) = self.local_types.get(id)
                        && matches!(orig_ty, Ty::Optional(_))
                        && !matches!(ty, Ty::Optional(_))
                    {
                        self.narrowed_ident_spans.insert(*span);
                    }
                    if let Some(orig_ty) = self.local_types.get(id)
                        && *orig_ty == Ty::Any
                        && ty != Ty::Any
                    {
                        self.narrowed_ident_types.insert(*span, ty.clone());
                    }
                    self.hover_info
                        .insert(*span, format!("{}: {}", name, self.display_ty(&ty)));
                    Ok(ty)
                } else if let Some(ty) = self.global_functions.get(&mangled_name).cloned() {
                    let is_extern = self.extern_fn_names.contains(&mangled_name)
                        || self.extern_fn_ids.contains(id);
                    let is_unsafe = self.unsafe_fn_names.contains(&mangled_name)
                        || self.unsafe_fn_ids.contains(id);
                    if !self.checking_direct_callee && (is_extern || is_unsafe) {
                        let msg = format!(
                            "Cannot use {} function '{}' as a first-class value; call it directly inside an 'unsafe' block or 'unsafe fn'",
                            if is_extern { "extern" } else { "unsafe" },
                            name
                        );
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(*span)
                                .with_hint("Call this function directly inside 'unsafe { ... }' or wrap it in a helper function"),
                        );
                        return Err(msg);
                    }
                    self.used_bindings_by_name.insert(name.to_string());
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.local_types.insert(*id, ty.clone());
                    if let Some(def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(*span, *def_span);
                    }
                    self.emit_deprecation_warning(name, &mangled_name, *span);
                    let sig = self.format_fn_signature(name, &mangled_name, &ty);
                    self.hover_info.insert(*span, sig);
                    Ok(ty)
                } else if let Some(ty) = self.global_vars.get(&mangled_name).cloned() {
                    self.used_bindings_by_name.insert(name.to_string());
                    self.env_insert(*id, ty.clone());
                    self.local_types.insert(*id, ty.clone());
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    if let Some(def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(*span, *def_span);
                    }
                    self.hover_info
                        .insert(*span, format!("{}: {}", name, self.display_ty(&ty)));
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
                    if let Some(args) = generic_args
                        && args.len() == 1
                    {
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
                    Err("List requires a type parameter, e.g. List<int>".to_string())
                } else if name == "Map" {
                    if let Some(args) = generic_args
                        && args.len() == 2
                    {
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
                    Err("Map requires two type parameters, e.g. Map<int, int>".to_string())
                } else if name == "Set" {
                    if let Some(args) = generic_args
                        && args.len() == 1
                    {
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
                    Err("Set requires a type parameter, e.g. Set<int>".to_string())
                } else if name == "StringBuilder" {
                    let inst_ty = Ty::StringBuilder;
                    self.env_insert(*id, inst_ty.clone());
                    self.local_types.insert(*id, inst_ty.clone());
                    Ok(inst_ty)
                } else if name == "Bytes" {
                    let inst_ty = Ty::Bytes;
                    self.env_insert(*id, inst_ty.clone());
                    self.local_types.insert(*id, inst_ty.clone());
                    Ok(inst_ty)
                } else if name.as_str() == "PACE_PKG_VERSION" {
                    self.hover_info
                        .insert(*span, "const PACE_PKG_VERSION: string".to_string());
                    Ok(Ty::String)
                } else {
                    let err_msg = format!("Cannot find value '{}' in this scope", name);
                    self.reporter.report(
                        Diagnostic::error(&err_msg)
                            .with_span(*span)
                            .with_code(ErrorCode::UndefinedType),
                    );
                    Err(err_msg)
                }
            }
            Expr::Unary { op, expr, .. } => {
                let inner_ty = self.check_expr(expr)?;
                match op {
                    pace_ast::UnaryOp::Neg => {
                        if inner_ty.is_numeric() {
                            Ok(inner_ty)
                        } else {
                            Err(format!(
                                "Unary '-' requires numeric type, found {}",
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
                        if (left_ty == right_ty && left_ty.is_numeric())
                            || (left_ty.is_int() && right_ty == Ty::Int)
                        {
                            Ok(left_ty)
                        } else if right_ty.is_int() && left_ty == Ty::Int {
                            Ok(right_ty)
                        } else if matches!(
                            (&left_ty, &right_ty),
                            (Ty::Float32, Ty::Float) | (Ty::Float, Ty::Float32)
                        ) {
                            Ok(Ty::Float32)
                        } else {
                            Err(format!(
                                "Type mismatch in binary operation: {} and {}",
                                self.display_ty(&left_ty),
                                self.display_ty(&right_ty)
                            ))
                        }
                    }
                    pace_ast::BinaryOp::BitAnd
                    | pace_ast::BinaryOp::BitOr
                    | pace_ast::BinaryOp::BitXor
                    | pace_ast::BinaryOp::Shl
                    | pace_ast::BinaryOp::Shr => {
                        if (left_ty == right_ty && left_ty.is_int())
                            || (left_ty.is_int() && right_ty == Ty::Int)
                        {
                            Ok(left_ty)
                        } else if right_ty.is_int() && left_ty == Ty::Int {
                            Ok(right_ty)
                        } else {
                            Err(format!(
                                "Bitwise operation requires integer operands, found {} and {}",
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
                        if (left_ty == right_ty && (left_ty.is_numeric() || left_ty == Ty::String))
                            || (left_ty.is_int() && right_ty == Ty::Int)
                            || (right_ty.is_int() && left_ty == Ty::Int)
                            || matches!(
                                (&left_ty, &right_ty),
                                (Ty::Float32, Ty::Float) | (Ty::Float, Ty::Float32)
                            )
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
                        } else if matches!(&right_ty, Ty::Optional(r_inner) if **r_inner == Ty::Void)
                        {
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
            Expr::OptionalMemberAccess {
                object,
                member,
                span,
            } => {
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
                // Disambiguated extension call: `ExtName(expr).method(...)`
                if let Expr::Call {
                    callee,
                    args: wrap_args,
                    span: wrap_span,
                    ..
                } = &**object
                    && wrap_args.len() == 1
                    && let Expr::Ident(_, ext_name, _, _) = &**callee
                {
                    let ext_id_opt = self
                        .current_module
                        .as_ref()
                        .and_then(|m| self.module_scopes.get(m))
                        .and_then(|s| s.visible_symbols.get(&ext_name.to_string()))
                        .and_then(|mangled| self.extension_names.get(mangled))
                        .copied()
                        .or_else(|| {
                            self.current_module.as_ref().and_then(|m| {
                                self.extension_names
                                    .get(&format!("{}_{}", m, ext_name))
                                    .copied()
                            })
                        });
                    if let Some(ext_id) = ext_id_opt {
                        let recv_ty = self.check_expr(&wrap_args[0].expr)?;
                        self.resolved_extension_wrappers.insert(*wrap_span);
                        return self
                            .resolve_extension_member_for_id(ext_id, &recv_ty, member, *span);
                    }
                }
                // Static extension method: `ExtName.staticMethod(...)`
                if let Expr::Ident(_, ext_name, _, _) = &**object {
                    let ext_id_opt = self
                        .current_module
                        .as_ref()
                        .and_then(|m| self.module_scopes.get(m))
                        .and_then(|s| s.visible_symbols.get(&ext_name.to_string()))
                        .and_then(|mangled| self.extension_names.get(mangled))
                        .copied()
                        .or_else(|| {
                            self.current_module.as_ref().and_then(|m| {
                                self.extension_names
                                    .get(&format!("{}_{}", m, ext_name))
                                    .copied()
                            })
                        });
                    if let Some(ext_id) = ext_id_opt {
                        return self.resolve_extension_static_member(ext_id, member, *span);
                    }
                }
                // Intercept module aliases (e.g. `d.hello` where `d` is an alias for `demo_lib`)
                if let Expr::Ident(id, name, _, _) = &**object
                    && let Some(curr) = &self.current_module
                    && let Some(scope) = self.module_scopes.get(curr)
                    && let Some((target_module, alias_filter)) =
                        scope.aliases.get(&name.to_string()).cloned()
                {
                    self.mark_import_alias_used(curr, name.as_str());
                    // It IS a module alias access!
                    let (allowed_by_filter, resolved_member) = match &alias_filter {
                        None | Some(pace_hir::ImportFilter::Wildcard) => (true, member.as_str()),
                        Some(pace_hir::ImportFilter::Named(items)) => {
                            if let Some(found) = items
                                .iter()
                                .find(|i| i.alias.unwrap_or(i.name).as_str() == member.as_str())
                            {
                                (true, found.name.as_str())
                            } else {
                                (false, member.as_str())
                            }
                        }
                    };
                    if !allowed_by_filter {
                        let err = format!(
                            "Symbol '{}' is not included in import filter on alias '{}'",
                            member, name
                        );
                        self.reporter
                            .report(Diagnostic::error(&err).with_span(*span));
                        return Err(err);
                    }
                    if let Some(target_scope) = self.module_scopes.get(&target_module) {
                        if target_scope.private_symbols.contains(resolved_member) {
                            let err = format!(
                                "Symbol '{}' is private in module '{}'",
                                resolved_member, target_module
                            );
                            self.reporter
                                .report(Diagnostic::error(&err).with_span(*span));
                            return Err(err);
                        }
                        if let Some(mangled_name) =
                            target_scope.exported_symbols.get(resolved_member)
                        {
                            // The object is a module reference. Record the target module so MirBuilder can use it.
                            self.resolved_global_names
                                .insert(*id, target_module.to_string());
                            self.used_bindings_by_name.insert(member.to_string());

                            if let Some(ty) = self.global_functions.get(mangled_name).cloned() {
                                self.resolved_member_methods
                                    .insert(*span, mangled_name.clone());
                                if let Some(def_span) = self.global_spans.get(mangled_name) {
                                    self.definition_info.insert(*span, *def_span);
                                }
                                return Ok(ty);
                            } else if let Some(ty) = self.global_vars.get(mangled_name).cloned() {
                                if let Some(def_span) = self.global_spans.get(mangled_name) {
                                    self.definition_info.insert(*span, *def_span);
                                }
                                return Ok(ty);
                            } else if let Some(&(hir_id, kind)) = self.named_types.get(mangled_name)
                            {
                                self.resolved_member_methods
                                    .insert(*span, mangled_name.clone());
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
            Expr::Call { callee, args, span } => self.check_call_expr(callee, args, *span),
            Expr::BuiltinCall(name, args, _) => self.check_builtin_call_expr(name, args),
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
                let (true_is, false_is) = self.extract_is_facts(cond);
                let pre_env = self.push_env_scope();
                let prev_expected = self.current_expected_ty.take();

                self.narrow_ids(&true_ids);
                self.narrow_is_facts(&true_is);
                let then_ty = if else_block.is_some() {
                    self.check_block_value(then_block, None, prev_expected.clone())?
                } else {
                    self.check_block(then_block, None)?;
                    Ty::Void
                };
                let then_diverges = self.block_always_diverges(then_block);
                let mut mutated = HashSet::new();
                self.collect_mutated_vars_in_block(then_block, &mut mutated);

                self.pop_env_scope(pre_env);
                let mut else_diverges = false;
                let else_ty = if let Some(else_b) = else_block {
                    self.narrow_ids(&false_ids);
                    self.narrow_is_facts(&false_is);
                    let ty = self.check_block_value(else_b, None, prev_expected.clone())?;
                    else_diverges = self.block_always_diverges(else_b);
                    self.collect_mutated_vars_in_block(else_b, &mut mutated);
                    Some(ty)
                } else {
                    None
                };

                self.current_expected_ty = prev_expected;
                self.pop_env_scope(pre_env);
                if then_diverges && !else_diverges {
                    self.narrow_ids(&false_ids);
                    self.narrow_is_facts(&false_is);
                } else if else_diverges && !then_diverges {
                    self.narrow_ids(&true_ids);
                    self.narrow_is_facts(&true_is);
                }
                for mid in mutated {
                    if let Some(orig) = self.local_types.get(&mid).cloned() {
                        self.env_insert(mid, orig);
                    }
                }
                let result_ty = match else_ty {
                    None => Ty::Void,
                    Some(e_ty) => {
                        if then_diverges && else_diverges {
                            Ty::Never
                        } else if then_diverges {
                            e_ty
                        } else if else_diverges {
                            then_ty
                        } else {
                            self.unify_types(&then_ty, &e_ty).unwrap_or({
                                if matches!(&self.current_expected_ty, Some(Ty::Any)) {
                                    Ty::Any
                                } else {
                                    Ty::Void
                                }
                            })
                        }
                    }
                };
                Ok(result_ty)
            }
            Expr::Unsafe { block, span } => {
                let prev_unsafe = self.in_unsafe_context;
                let prev_used = self.unsafe_used;
                let prev_expected = self.current_expected_ty.clone();
                if prev_unsafe {
                    self.reporter.report(
                        Diagnostic::warning("unnecessary `unsafe` block")
                            .with_span(*span)
                            .with_hint("The enclosing function or block is already `unsafe`"),
                    );
                }
                self.in_unsafe_context = true;
                self.unsafe_used = false;
                let res = self.check_block_value(block, None, prev_expected);
                if !prev_unsafe && !self.unsafe_used && res.is_ok() {
                    self.reporter.report(
                        Diagnostic::warning("unnecessary `unsafe` block")
                            .with_span(*span)
                            .with_hint("Remove the `unsafe` block"),
                    );
                }
                self.in_unsafe_context = prev_unsafe;
                self.unsafe_used = prev_used || self.unsafe_used;
                res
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
                let (true_is, _) = self.extract_is_facts(cond);
                let pre_env = self.push_env_scope();
                self.narrow_ids(&true_ids);
                self.narrow_is_facts(&true_is);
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
                        let mut d = Diagnostic::error("Cannot reassign immutable variable")
                            .with_span(*span)
                            .with_code(ErrorCode::ImmutableAssignment)
                            .with_hint("Declare this variable with 'var' instead of 'let' to make it mutable");
                        if let Some((_, _, decl_span)) =
                            self.declared_bindings.iter().find(|(bid, _, _)| bid == id)
                        {
                            d = d.with_secondary_label(
                                *decl_span,
                                "declared as immutable 'let' here",
                            );
                        }
                        self.reporter.report(d);
                    }
                } else if let Expr::MemberAccess { object, member, .. } = &**target {
                    self.check_member_target_mutability(object, member, *span);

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
                if !self.is_assignable(&target_ty, &val_ty) {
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
                if let Expr::Ident(id, _, _, _) = &**target
                    && matches!(target_ty, Ty::Optional(_))
                {
                    if !matches!(val_ty, Ty::Optional(_)) && !self.captured_vars.contains(id) {
                        self.env_insert(*id, val_ty);
                    } else {
                        self.env_insert(*id, target_ty.clone());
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
                let param_hints = self.closure_param_hints.take();
                let expected_sig = match &self.current_expected_ty {
                    Some(Ty::Closure(p_tys, r_ty)) | Some(Ty::Function(p_tys, r_ty)) => {
                        Some((p_tys.clone(), (**r_ty).clone()))
                    }
                    _ => None,
                };
                let inferred_param_tys = expected_sig
                    .as_ref()
                    .filter(|(p_tys, _)| p_tys.len() == params.len())
                    .map(|(p_tys, _)| p_tys.clone())
                    .or_else(|| param_hints.filter(|p_tys| p_tys.len() == params.len()));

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
                        if let Some((_, r_ty)) = &expected_sig {
                            self.current_expected_ty = Some(r_ty.clone());
                        }
                        let t = self.check_expr(e)?;
                        self.current_expected_ty = prev_expected;
                        t
                    }
                    pace_hir::ClosureBody::Block(b) => {
                        let prev_ret = self.current_return_ty.take();
                        let prev_inferring = self.is_inferring_return_ty;
                        let mut block_ret = Ty::Void;
                        if let Some((_, r_ty)) = &expected_sig {
                            self.current_return_ty = Some(r_ty.clone());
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
                } else if let Some((_, exp_r)) = &expected_sig
                    && self.is_assignable(exp_r, &ret_ty)
                {
                    exp_r.clone()
                } else {
                    ret_ty.clone()
                };

                if !self.is_assignable(&expected_ret, &ret_ty) && expected_ret != Ty::Void {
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
                    self.reporter.report(
                        Diagnostic::error(
                            "`await` can only be used inside `async` functions or closures",
                        )
                        .with_span(*span),
                    );
                }
                let inner_ty = self.check_expr(inner)?;
                match inner_ty {
                    Ty::Future(t) => Ok(*t),
                    _ => {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "`await` requires a Future type, found {}",
                                self.display_ty(&inner_ty)
                            ))
                            .with_span(*span),
                        );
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
                                return Err("Cannot use '?' on optional in non-optional function"
                                    .to_string());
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
            Expr::ListLiteral(elements, span) => {
                if let Some(Ty::Array(elem_ty, expected_len)) = self.current_expected_ty.clone() {
                    if elements.len() != expected_len {
                        let msg = format!(
                            "Expected array of length {}, found {} element(s)",
                            expected_len,
                            elements.len()
                        );
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(*span)
                                .with_code(ErrorCode::TypeMismatch),
                        );
                        return Err(msg);
                    }
                    let prev_exp = self.current_expected_ty.take();
                    for elem in elements {
                        self.current_expected_ty = Some((*elem_ty).clone());
                        let actual_ty = self.check_expr(elem)?;
                        if !self.is_assignable(&elem_ty, &actual_ty) {
                            self.reporter.report(
                                Diagnostic::error(format!(
                                    "Array element type mismatch: expected {}, found {}",
                                    self.display_ty(&elem_ty),
                                    self.display_ty(&actual_ty)
                                ))
                                .with_span(elem.span())
                                .with_code(ErrorCode::TypeMismatch),
                            );
                        }
                    }
                    self.current_expected_ty = prev_exp;
                    return Ok(Ty::Array(elem_ty, expected_len));
                }
                let expected_elem = match &self.current_expected_ty {
                    Some(Ty::List(inner)) => Some((**inner).clone()),
                    _ => None,
                };
                let allow_any_unify = matches!(&self.current_expected_ty, Some(Ty::Any))
                    || matches!(&expected_elem, Some(Ty::Any));
                if elements.is_empty() {
                    if let Some(inner) = expected_elem {
                        return Ok(Ty::List(Box::new(inner)));
                    }
                    return Ok(Ty::List(Box::new(Ty::Int)));
                }

                let prev_exp = self.current_expected_ty.take();
                self.current_expected_ty = expected_elem
                    .clone()
                    .or_else(|| allow_any_unify.then_some(Ty::Any));
                let mut first_elem_ty = self.check_expr(&elements[0])?;
                self.current_expected_ty = prev_exp;

                for elem in &elements[1..] {
                    let prev_exp = self.current_expected_ty.take();
                    self.current_expected_ty = expected_elem
                        .clone()
                        .or_else(|| allow_any_unify.then_some(Ty::Any))
                        .or_else(|| Some(first_elem_ty.clone()));
                    let elem_ty = self.check_expr(elem)?;
                    self.current_expected_ty = prev_exp;
                    if let Some(unified) = self.unify_types(&first_elem_ty, &elem_ty) {
                        first_elem_ty = unified;
                    } else if let Some(ref exp) = expected_elem
                        && self.is_assignable(exp, &first_elem_ty)
                        && self.is_assignable(exp, &elem_ty)
                    {
                        first_elem_ty = exp.clone();
                    } else if allow_any_unify {
                        first_elem_ty = Ty::Any;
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
                let expected_kv = match &self.current_expected_ty {
                    Some(Ty::Map(k, v)) => Some(((**k).clone(), (**v).clone())),
                    _ => None,
                };
                let allow_any_val_unify = matches!(&self.current_expected_ty, Some(Ty::Any))
                    || matches!(&expected_kv, Some((_, Ty::Any)));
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

                let val_expected = expected_kv
                    .as_ref()
                    .map(|(_, v)| v.clone())
                    .or_else(|| allow_any_val_unify.then_some(Ty::Any));
                let prev_exp = self.current_expected_ty.take();
                self.current_expected_ty = expected_kv.as_ref().map(|(k, _)| k.clone());
                let first_k_ty = self.check_expr(&entries[0].0)?;
                self.current_expected_ty = val_expected.clone();
                let mut first_v_ty = self.check_expr(&entries[0].1)?;
                self.current_expected_ty = prev_exp;

                for (k, v) in &entries[1..] {
                    let prev_exp = self.current_expected_ty.take();
                    self.current_expected_ty = expected_kv.as_ref().map(|(ek, _)| ek.clone());
                    let k_ty = self.check_expr(k)?;
                    self.current_expected_ty = val_expected.clone();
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
                    } else if allow_any_val_unify {
                        first_v_ty = Ty::Any;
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
                    self.current_expected_ty =
                        expected_elem.clone().or_else(|| Some(first_ty.clone()));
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
            Expr::Tuple(elements, span) => {
                let expected_elems = if let Some(Ty::Struct(id)) = &self.current_expected_ty {
                    self.struct_defs.get(id).and_then(|fields| {
                        if fields.len() == elements.len()
                            && fields
                                .iter()
                                .enumerate()
                                .all(|(i, f)| f.name == format!("_{}", i))
                        {
                            Some(fields.iter().map(|f| f.ty.clone()).collect::<Vec<_>>())
                        } else {
                            None
                        }
                    })
                } else {
                    None
                };
                let mut elem_tys = Vec::with_capacity(elements.len());
                for (i, elem) in elements.iter().enumerate() {
                    let prev_exp = self.current_expected_ty.take();
                    if let Some(ref exp_list) = expected_elems {
                        self.current_expected_ty = Some(exp_list[i].clone());
                    }
                    let elem_ty = self.check_expr(elem)?;
                    self.current_expected_ty = prev_exp;
                    let final_ty = if let Some(ref exp_list) = expected_elems
                        && self.is_assignable(&exp_list[i], &elem_ty)
                    {
                        exp_list[i].clone()
                    } else {
                        elem_ty
                    };
                    elem_tys.push(final_ty);
                }
                let id = self.ensure_tuple_struct(&elem_tys);
                self.resolved_tuple_ids.insert(*span, id);
                Ok(Ty::Struct(id))
            }
            Expr::Is { expr, ty, span } => {
                self.resolve_cast_target(expr, ty, *span)?;
                Ok(Ty::Bool)
            }
            Expr::AsOpt { expr, ty, span } => {
                let target_ty = self.resolve_cast_target(expr, ty, *span)?;
                Ok(Self::wrap_optional(&target_ty))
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
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(*span));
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
            Expr::Index {
                target,
                index,
                span,
            } => {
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
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(*span));
                        Err(msg)
                    }
                }
            }
        }
    }

    fn resolve_cast_target(
        &mut self,
        expr: &Expr,
        ty: &pace_ast::Type,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        self.check_expr(expr)?;
        let target_ty = self
            .resolve_type(ty)
            .or_else(|orig_err| {
                self.resolve_trait_hir_id(ty, self.current_module.as_deref())
                    .map(Ty::DynTrait)
                    .map_err(|_| orig_err)
            })
            .inspect_err(|e| {
                self.reporter.report(
                    Diagnostic::error(e.clone())
                        .with_span(ty.span())
                        .with_code(ErrorCode::UndefinedType),
                );
            })?;
        self.resolved_type_casts.insert(span, target_ty.clone());
        Ok(target_ty)
    }
}
