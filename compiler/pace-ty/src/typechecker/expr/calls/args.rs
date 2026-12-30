use super::super::super::TypeChecker;
use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};
use pace_hir::Expr;

impl TypeChecker {
    pub(in super::super) fn check_builtin_call_expr(
        &mut self,
        name: &str,
        args: &[Expr],
    ) -> Result<Ty, String> {
        let mut arg_types = Vec::new();
        for arg in args {
            arg_types.push(self.check_expr(arg)?);
        }

        if name == "print" || name == "println" {
            if arg_types.len() != 1 {
                return Err(format!("{} takes exactly 1 argument", name));
            }
            Ok(Ty::Void)
        } else if name == "packageVersion" {
            if !arg_types.is_empty() {
                return Err(format!(
                    "packageVersion() takes 0 arguments, got {}",
                    arg_types.len()
                ));
            }
            Ok(Ty::String)
        } else if name.starts_with("pace_") {
            let Some((param_tys, ret_ty)) = crate::builtins::lookup_pace_builtin(name) else {
                return Err(format!("Unknown runtime builtin '{}'", name));
            };
            if arg_types.len() != param_tys.len() {
                return Err(format!(
                    "{} expects {} argument(s), got {}",
                    name,
                    param_tys.len(),
                    arg_types.len()
                ));
            }
            for (idx, (actual, expected_bty)) in arg_types.iter().zip(param_tys.iter()).enumerate()
            {
                let expected = expected_bty.to_ty();
                if !self.is_assignable(actual, &expected) {
                    return Err(format!(
                        "Argument {} of {} expected '{}', found '{}'",
                        idx + 1,
                        name,
                        self.display_ty(&expected),
                        self.display_ty(actual)
                    ));
                }
            }
            Ok(ret_ty.to_ty())
        } else if name == "assert" {
            if arg_types.is_empty() || arg_types.len() > 2 {
                return Err(
                    "assert takes 1 or 2 arguments: assert(condition, [message])".to_string(),
                );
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
                Ok(Ty::Result(
                    Box::new(Ty::Never),
                    Box::new(arg_types[0].clone()),
                ))
            }
        } else {
            Err(format!("Unknown builtin: {}", name))
        }
    }

    pub(in super::super) fn check_expr_with_param_hints(
        &mut self,
        expr: &Expr,
        hints: Vec<Ty>,
    ) -> Result<Ty, String> {
        let prev = self.closure_param_hints.replace(hints);
        let res = self.check_expr(expr);
        self.closure_param_hints = prev;
        res
    }

    pub(in super::super) fn resolve_callee_param_names(
        &self,
        callee: &Expr,
    ) -> (String, Option<Vec<String>>) {
        match callee {
            Expr::Ident(id, name, _, _) => {
                if let Some(mangled) = self.resolved_global_names.get(id)
                    && let Some(p_names) = self.fn_param_names.get(mangled)
                {
                    return (mangled.clone(), Some(p_names.clone()));
                }
                (
                    name.to_string(),
                    self.fn_param_names.get(&name.to_string()).cloned(),
                )
            }
            Expr::MemberAccess {
                object,
                member,
                span,
            }
            | Expr::OptionalMemberAccess {
                object,
                member,
                span,
            } => {
                if let Some(method_name) = self.resolved_member_methods.get(span)
                    && let Some(p_names) = self.fn_param_names.get(method_name)
                {
                    return (method_name.clone(), Some(p_names.clone()));
                }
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

    pub(in super::super) fn param_has_defaults(
        &self,
        fn_key: &str,
        strip_self: bool,
    ) -> Option<Vec<bool>> {
        self.fn_param_defaults.get(fn_key).map(|ds| {
            let slice = if strip_self && !ds.is_empty() {
                &ds[1..]
            } else {
                ds.as_slice()
            };
            slice.iter().map(|d| d.is_some()).collect()
        })
    }

    pub(in super::super) fn check_named_or_positional_args(
        &mut self,
        args: &[pace_hir::HirCallArg],
        param_tys: &[Ty],
        param_names: Option<&[String]>,
        param_defaults: Option<&[bool]>,
        callee_name: &str,
        span: pace_span::Span,
    ) -> Result<(), String> {
        self.check_named_or_positional_args_inner(
            args,
            param_tys,
            param_names,
            param_defaults,
            (callee_name, span, false),
        )
    }

    pub(in super::super) fn check_named_or_positional_args_inner(
        &mut self,
        args: &[pace_hir::HirCallArg],
        param_tys: &[Ty],
        param_names: Option<&[String]>,
        param_defaults: Option<&[bool]>,
        call_info: (&str, pace_span::Span, bool),
    ) -> Result<(), String> {
        let (callee_name, span, allow_fn_ptr) = call_info;
        let has_named = args.iter().any(|a| a.label.is_some());
        if !has_named {
            if args.len() > param_tys.len() {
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
            for (i, pace_hir::HirCallArg { expr: fexpr, .. }) in args.iter().enumerate() {
                let prev_expected = self.current_expected_ty.take();
                self.current_expected_ty = Some(param_tys[i].clone());
                let fty = self.check_expr(fexpr)?;
                self.current_expected_ty = prev_expected;
                let fn_ptr_match = allow_fn_ptr
                    && matches!(
                        (&param_tys[i], &fty),
                        (Ty::Closure(tp, tr), Ty::Function(sp, sr))
                            if tp.len() == sp.len()
                                && tp.iter().zip(sp.iter()).all(|(a, b)| self.is_assignable(a, b))
                                && self.is_assignable(tr, sr)
                    );
                if !self.is_assignable(&param_tys[i], &fty) && !fn_ptr_match {
                    let msg = format!(
                        "Argument {} expects type {}, got {}",
                        i,
                        self.display_ty(&param_tys[i]),
                        self.display_ty(&fty)
                    );
                    return Err(self.report_type_mismatch(msg, fexpr.span(), &param_tys[i], &fty));
                }
            }
            for i in args.len()..param_tys.len() {
                let has_default = param_defaults
                    .and_then(|ds| ds.get(i).copied())
                    .unwrap_or(false);
                if !has_default && !matches!(param_tys[i], Ty::Optional(_)) {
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
                    let msg = format!(
                        "Duplicate argument for parameter '{}' in call to '{}'",
                        lbl, callee_name
                    );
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
            let has_default = param_defaults
                .and_then(|ds| ds.get(i).copied())
                .unwrap_or(false);
            if !is_filled && !has_default && !matches!(param_tys[i], Ty::Optional(_)) {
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
}

pub(in super::super) fn infer_generic_args_from_param(
    param_ty: &pace_ast::Type,
    arg_ty: &Ty,
    generic_params: &[(
        pace_span::Symbol,
        Vec<pace_ast::Type>,
        Option<pace_ast::Type>,
    )],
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
            infer_generic_args_from_param(
                &args_p[0],
                elem_a,
                generic_params,
                named_types,
                inferred,
            );
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Set(elem_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Set")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(
                &args_p[0],
                elem_a,
                generic_params,
                named_types,
                inferred,
            );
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
            infer_generic_args_from_param(
                &args_p[0],
                inner_a,
                generic_params,
                named_types,
                inferred,
            );
        }
        (pace_ast::Type::Generic(base_p, args_p, _), Ty::Optional(inner_a))
            if matches!(base_p.as_ref(), pace_ast::Type::Named(id) if id.name == "Option")
                && args_p.len() == 1 =>
        {
            infer_generic_args_from_param(
                &args_p[0],
                inner_a,
                generic_params,
                named_types,
                inferred,
            );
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

pub(in super::super) fn ty_to_ast_type(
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
        Ty::Bytes => Some(named("Bytes")),
        Ty::CStr => Some(named("CStr")),
        Ty::Int8 => Some(named("i8")),
        Ty::Int16 => Some(named("i16")),
        Ty::Int32 => Some(named("i32")),
        Ty::Int64 => Some(named("i64")),
        Ty::UInt8 => Some(named("uint8")),
        Ty::UInt16 => Some(named("u16")),
        Ty::UInt32 => Some(named("u32")),
        Ty::UInt64 => Some(named("u64")),
        Ty::Float32 => Some(named("f32")),
        Ty::Ptr(inner) => {
            if **inner == Ty::Void {
                Some(named("Ptr"))
            } else {
                Some(pace_ast::Type::Generic(
                    Box::new(named("Ptr")),
                    vec![ty_to_ast_type(inner, named_types, span)?],
                    span,
                ))
            }
        }
        Ty::Any => Some(named("Any")),
        Ty::Optional(inner) => Some(pace_ast::Type::Optional(
            Box::new(ty_to_ast_type(inner, named_types, span)?),
            span,
        )),
        Ty::List(elem) => Some(pace_ast::Type::Generic(
            Box::new(named("List")),
            vec![ty_to_ast_type(elem, named_types, span)?],
            span,
        )),
        Ty::Array(elem, len) => Some(pace_ast::Type::Array(
            Box::new(ty_to_ast_type(elem, named_types, span)?),
            *len,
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
        Ty::Weak(inner) => Some(pace_ast::Type::Generic(
            Box::new(named("Weak")),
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
        Ty::DynTrait(_) => None,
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
