use pace_hir::{Expr, HirCallArg};

use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::super::TypeChecker;

impl TypeChecker {
    pub(super) fn check_call_expr(
        &mut self,
        callee: &Expr,
        args: &[HirCallArg],
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let mut generic_instantiation = None;
        if let Expr::Ident(callee_id, name, _, _) = callee
            && name.as_str() == "Weak"
        {
            if args.len() != 1 {
                return Err(format!("Weak() expects 1 argument, got {}", args.len()));
            }
            let arg_ty = self.check_expr(&args[0].expr)?;
            let inner_ty = match arg_ty {
                Ty::Optional(inner) => {
                    if *inner == Ty::Void {
                        if let Some(Ty::Weak(exp_inner)) = &self.current_expected_ty {
                            *exp_inner.clone()
                        } else {
                            return Err(
                                "Cannot infer Weak<T> type from null; add a type annotation"
                                    .to_string(),
                            );
                        }
                    } else {
                        *inner
                    }
                }
                other => other,
            };
            if !Self::is_strong_rc_ty(&inner_ty) {
                return Err(format!(
                    "Weak<T> requires a reference-counted type, found '{}'",
                    self.display_ty(&inner_ty)
                ));
            }
            let weak_ty = Ty::Weak(Box::new(inner_ty));
            self.local_types.insert(*callee_id, weak_ty.clone());
            return Ok(weak_ty);
        }
        if let Expr::Ident(callee_id, name, generic_args, _) = callee
            && (name.as_str() == "sizeOf" || name.as_str() == "alignOf")
        {
            if !args.is_empty() {
                return Err(format!(
                    "{}() expects 0 arguments, got {}",
                    name.as_str(),
                    args.len()
                ));
            }
            let Some(gargs) = generic_args else {
                return Err(format!(
                    "{}<T>() requires 1 type argument (e.g. {}<int>())",
                    name.as_str(),
                    name.as_str()
                ));
            };
            if gargs.len() != 1 {
                return Err(format!(
                    "{}<T>() expects 1 type argument, got {}",
                    name.as_str(),
                    gargs.len()
                ));
            }
            let resolved_ty = self.resolve_type(&gargs[0])?;
            self.local_types.insert(*callee_id, resolved_ty);
            return Ok(Ty::Int);
        }
        if let Expr::Ident(_, name, _, _) = callee
            && name.as_str() == "packageVersion"
        {
            if !args.is_empty() {
                return Err(format!(
                    "packageVersion() takes 0 arguments, got {}",
                    args.len()
                ));
            }
            return Ok(Ty::String);
        }
        if let Expr::Ident(callee_id, name, generic_args, callee_span) = callee {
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
                    self.resolved_member_methods
                        .insert(*callee_span, mono_name.clone());
                    self.resolved_global_names.insert(*callee_id, mono_name);
                    generic_instantiation = Some(func_ty);
                }
            } else if let Some(gname) = gname
                && let Some(template) = self.generic_templates.get(gname).cloned()
            {
                if let pace_hir::Decl::Function {
                    generic_params,
                    params,
                    ..
                } = template
                {
                    let generic_params = generic_params.unwrap_or_default();
                    let mut inferred_args = std::collections::HashMap::new();
                    for (i, pace_hir::HirCallArg { expr: arg_expr, .. }) in args.iter().enumerate()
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
                            && let Some(ast_ty) = ty_to_ast_type(ty, &self.named_types, span)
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
                        self.resolved_member_methods
                            .insert(*callee_span, mono_name.clone());
                        self.resolved_global_names.insert(*callee_id, mono_name);
                        generic_instantiation = Some(func_ty);
                    }
                }
            }
        } else if let Expr::MemberAccess {
            object,
            member,
            span: callee_span,
        }
        | Expr::OptionalMemberAccess {
            object,
            member,
            span: callee_span,
        } = callee
            && let Some(obj_ty) = match object.as_ref() {
                Expr::Ident(oid, _, _, _) => self.env.get(oid).cloned(),
                _ => None,
            }
            && let Some(hir_id) = match match &obj_ty {
                Ty::Optional(inner)
                    if matches!(callee, Expr::OptionalMemberAccess { .. })
                        || Self::is_optional_chain_expr(object) =>
                {
                    inner.as_ref()
                }
                other => other,
            } {
                Ty::Class(id) | Ty::Struct(id) | Ty::Actor(id) => Some(*id),
                _ => None,
            }
            && let Some(template_key) = {
                let mut found = None;
                let mut curr_id = Some(hir_id);
                while let Some(cid) = curr_id {
                    let cname = self
                        .named_types
                        .iter()
                        .find(|(_, (nid, _))| *nid == cid)
                        .map(|(n, _)| n.as_str())
                        .unwrap_or("");
                    let key = format!("{}_{}", cname, member);
                    if self.generic_templates.contains_key(&key) {
                        found = Some(key);
                        break;
                    }
                    curr_id = self.class_parents.get(&cid).copied();
                }
                found
            }
        {
            let Some(template) = self.generic_templates.get(&template_key).cloned() else {
                return Err(format!(
                    "ICE: generic template '{}' disappeared during call resolution",
                    template_key
                ));
            };
            if let pace_hir::Decl::Function {
                generic_params,
                params,
                ..
            } = template
            {
                let generic_params = generic_params.unwrap_or_default();
                let mut inferred_args = std::collections::HashMap::new();
                // Skip leading `self` parameter when matching call arguments.
                let param_offset = usize::from(
                    params
                        .first()
                        .is_some_and(|(_, pn, _)| pn.as_str() == "self"),
                );
                for (i, pace_hir::HirCallArg { expr: arg_expr, .. }) in args.iter().enumerate() {
                    if i + param_offset < params.len() {
                        let arg_ty = self.check_expr(arg_expr)?;
                        let (_, _, param_ty) = &params[i + param_offset];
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
                        && let Some(ast_ty) = ty_to_ast_type(ty, &self.named_types, span)
                    {
                        ast_args.push(ast_ty);
                    }
                }
                if ast_args.len() == generic_params.len()
                    && let Ok((func_ty, mono_name)) =
                        self.instantiate_generic_named(&template_key, &ast_args)
                {
                    self.resolved_member_methods
                        .insert(*callee_span, mono_name.clone());
                    self.used_bindings_by_name.insert(mono_name);
                    generic_instantiation = Some(func_ty);
                }
            }
        } else if let Expr::MemberAccess { object, member, .. }
        | Expr::OptionalMemberAccess { object, member, .. } = callee
            && matches!(member.as_str(), "len" | "isEmpty" | "isNotEmpty")
            && args.is_empty()
        {
            let obj_ty = self.check_expr(object)?;
            let is_opt = matches!(callee, Expr::OptionalMemberAccess { .. })
                || Self::is_optional_chain_expr(object);
            let target_ty = match &obj_ty {
                Ty::Optional(inner) if is_opt => inner.as_ref(),
                _ => &obj_ty,
            };
            if matches!(
                target_ty,
                Ty::List(_)
                    | Ty::Map(_, _)
                    | Ty::Set(_)
                    | Ty::String
                    | Ty::StringBuilder
                    | Ty::Bytes
            ) {
                let base = if member == "len" { Ty::Int } else { Ty::Bool };
                return Ok(if matches!(&obj_ty, Ty::Optional(_)) && is_opt {
                    Self::wrap_optional(&base)
                } else {
                    base
                });
            }
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && matches!(member.as_str(), "zero" | "null" | "alloc" | "cast")
            && let Expr::Ident(obj_id, obj_name, generic_args, _) = object.as_ref()
            && obj_name == "Ptr"
        {
            let elem_ty = if let Some(gargs) = generic_args
                && gargs.len() == 1
            {
                self.resolve_type(&gargs[0])?
            } else if let Some(Ty::Ptr(inner)) = &self.current_expected_ty {
                (**inner).clone()
            } else if member == "zero" {
                Ty::Void
            } else {
                return Err(format!(
                    "Ptr.{}() requires a type parameter, e.g. Ptr<int>.{}()",
                    member, member
                ));
            };
            let ptr_ty = Ty::Ptr(Box::new(elem_ty));
            match member.as_str() {
                "zero" | "null" => {
                    if !args.is_empty() {
                        return Err(format!(
                            "Ptr.{}() expects 0 arguments, got {}",
                            member,
                            args.len()
                        ));
                    }
                }
                "alloc" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.alloc()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    if args.len() != 1 {
                        return Err(format!(
                            "Ptr.alloc() expects 1 argument (count: int), got {}",
                            args.len()
                        ));
                    }
                    let count_ty = self.check_expr(&args[0].expr)?;
                    if count_ty != Ty::Int {
                        return Err(format!(
                            "Ptr.alloc() expects 'int' count, found '{}'",
                            self.display_ty(&count_ty)
                        ));
                    }
                }
                "cast" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.cast()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    if args.len() != 1 {
                        return Err(format!("Ptr.cast() expects 1 argument, got {}", args.len()));
                    }
                    let src_ty = self.check_expr(&args[0].expr)?;
                    if !matches!(src_ty, Ty::Ptr(_)) {
                        return Err(format!(
                            "Ptr.cast() expects a Ptr argument, found '{}'",
                            self.display_ty(&src_ty)
                        ));
                    }
                }
                other => {
                    return Err(format!("ICE: unexpected Ptr method '{}'", other));
                }
            }
            self.local_types.insert(*obj_id, ptr_ty.clone());
            return Ok(ptr_ty);
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && matches!(
                member.as_str(),
                "ofSize" | "fromString" | "fromList" | "fromPtr"
            )
            && let Expr::Ident(obj_id, obj_name, _, _) = object.as_ref()
            && obj_name == "Bytes"
        {
            if member == "fromPtr" {
                self.require_unsafe(
                    "Raw pointer operation 'Bytes.fromPtr()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                    span,
                )?;
                if args.len() != 2 {
                    return Err(format!(
                        "Bytes.fromPtr() expects 2 arguments (ptr: Ptr<uint8>, len: int), got {}",
                        args.len()
                    ));
                }
                let ptr_ty = self.check_expr(&args[0].expr)?;
                let expected_ptr = Ty::Ptr(Box::new(Ty::UInt8));
                if ptr_ty != expected_ptr && ptr_ty != Ty::Ptr(Box::new(Ty::Void)) {
                    return Err(format!(
                        "Bytes.fromPtr() expects 'Ptr<uint8>' or 'Ptr', found '{}'",
                        self.display_ty(&ptr_ty)
                    ));
                }
                let len_ty = self.check_expr(&args[1].expr)?;
                if len_ty != Ty::Int {
                    return Err(format!(
                        "Bytes.fromPtr() expects 'int' length, found '{}'",
                        self.display_ty(&len_ty)
                    ));
                }
                self.local_types.insert(*obj_id, Ty::Bytes);
                return Ok(Ty::Bytes);
            }
            if args.len() != 1 {
                return Err(format!(
                    "Bytes.{}() expects 1 argument, got {}",
                    member,
                    args.len()
                ));
            }
            let expected = match member.as_str() {
                "ofSize" => Ty::Int,
                "fromString" => Ty::String,
                "fromList" => Ty::List(Box::new(Ty::Int)),
                other => {
                    return Err(format!("ICE: unexpected Bytes method '{}'", other));
                }
            };
            let arg_ty = self.check_expr(&args[0].expr)?;
            if arg_ty != expected {
                return Err(format!(
                    "Bytes.{}() expects '{}', found '{}'",
                    member,
                    self.display_ty(&expected),
                    self.display_ty(&arg_ty)
                ));
            }
            self.local_types.insert(*obj_id, Ty::Bytes);
            return Ok(Ty::Bytes);
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && member == "addr"
        {
            self.require_unsafe(
                "Raw pointer operation 'addr()' requires an 'unsafe' block or 'unsafe fn'"
                    .to_string(),
                span,
            )?;
            if !args.is_empty() {
                return Err(format!("addr() expects 0 arguments, got {}", args.len()));
            }
            let Expr::Ident(var_id, var_name, None, _) = object.as_ref() else {
                let msg = "addr() requires a mutable 'var' local variable".to_string();
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(object.span())
                        .with_hint("Bind the value to a 'var' local first, then call '.addr()'"),
                );
                return Err(msg);
            };
            if !self.mutability_env.get(var_id).copied().unwrap_or(false) {
                let msg = format!(
                    "Cannot take address of immutable binding '{}'; declare it with 'var'",
                    var_name
                );
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(object.span())
                        .with_hint(format!("Change 'let {}' to 'var {}'", var_name, var_name)),
                );
                return Err(msg);
            }
            self.initialized_bindings.insert(*var_id);
            let inner_ty = self.check_expr(object)?;
            return Ok(Ty::Ptr(Box::new(inner_ty)));
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && member == "withCapacity"
            && let Expr::Ident(obj_id, obj_name, generic_args, _) = object.as_ref()
            && (obj_name == "List" || obj_name == "Map" || obj_name == "StringBuilder")
        {
            if args.len() != 1 {
                return Err(format!(
                    "{}.withCapacity() expects 1 argument (capacity: int), got {}",
                    obj_name,
                    args.len()
                ));
            }
            let cap_ty = self.check_expr(&args[0].expr)?;
            if cap_ty != Ty::Int {
                return Err(format!(
                    "{}.withCapacity() expects 'int' capacity, found '{}'",
                    obj_name,
                    self.display_ty(&cap_ty)
                ));
            }
            if obj_name == "StringBuilder" {
                self.local_types.insert(*obj_id, Ty::StringBuilder);
                return Ok(Ty::StringBuilder);
            }
            let col_ty = if obj_name == "List" {
                if let Some(gargs) = generic_args
                    && gargs.len() == 1
                {
                    Ty::List(Box::new(self.resolve_type(&gargs[0])?))
                } else if let Some(Ty::List(inner)) = &self.current_expected_ty {
                    Ty::List(inner.clone())
                } else {
                    return Err(
                        "List.withCapacity() requires a type parameter or expected List<T> type"
                            .to_string(),
                    );
                }
            } else if let Some(gargs) = generic_args
                && gargs.len() == 2
            {
                let k = self.resolve_type(&gargs[0])?;
                let v = self.resolve_type(&gargs[1])?;
                self.validate_hashable_collection_key(&k, "Map")?;
                Ty::Map(Box::new(k), Box::new(v))
            } else if let Some(Ty::Map(k, v)) = &self.current_expected_ty {
                Ty::Map(k.clone(), v.clone())
            } else {
                return Err(
                    "Map.withCapacity() requires type parameters or expected Map<K, V> type"
                        .to_string(),
                );
            };
            self.local_types.insert(*obj_id, col_ty.clone());
            return Ok(col_ty);
        } else if let Expr::MemberAccess { object, member, .. } = callee
            && (member == "map"
                || member == "mapError"
                || member == "reduce"
                || member == "flatMap"
                || member == "mapValues"
                || member == "mapKeys"
                || member == "zip"
                || member == "enumerate"
                || member == "addAll")
        {
            let obj_ty = self.check_expr(object)?;
            if let Ty::List(elem_ty) = obj_ty {
                if member == "map" || member == "flatMap" {
                    let label = if member == "flatMap" {
                        "List.flatMap"
                    } else {
                        "List.map"
                    };
                    if args.len() != 1 {
                        return Err(format!(
                            "{}() expects 1 argument, found {}",
                            label,
                            args.len()
                        ));
                    }
                    let fn_ty =
                        self.check_expr_with_param_hints(&args[0].expr, vec![*elem_ty.clone()])?;
                    let (params, ret) = match fn_ty {
                        Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                        other => {
                            return Err(format!(
                                "{}() requires a function or closure, found {}",
                                label,
                                self.display_ty(&other)
                            ));
                        }
                    };
                    if params.len() != 1 {
                        return Err(format!(
                            "{}() callback must take 1 parameter, found {}",
                            label,
                            params.len()
                        ));
                    }
                    if !self.is_assignable(&params[0], &elem_ty) {
                        return Err(format!(
                            "{}() callback parameter type mismatch: expected {}, found {}",
                            label,
                            self.display_ty(&elem_ty),
                            self.display_ty(&params[0])
                        ));
                    }
                    if member == "flatMap" {
                        if let Ty::List(inner_ret) = *ret {
                            return Ok(Ty::List(inner_ret));
                        }
                        return Err(format!(
                            "List.flatMap() callback must return a List<T>, found {}",
                            self.display_ty(&ret)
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
                    let fn_ty = self.check_expr_with_param_hints(
                        &args[1].expr,
                        vec![init_ty.clone(), *elem_ty.clone()],
                    )?;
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
                } else if member == "zip" {
                    if args.len() != 1 {
                        return Err(format!(
                            "List.zip() expects 1 argument, found {}",
                            args.len()
                        ));
                    }
                    let other_ty = self.check_expr(&args[0].expr)?;
                    if !matches!(other_ty, Ty::List(_)) {
                        return Err(format!(
                            "List.zip() expects a List argument, found {}",
                            self.display_ty(&other_ty)
                        ));
                    }
                    return Ok(Ty::List(Box::new(Ty::List(Box::new(Ty::Any)))));
                } else if member == "enumerate" {
                    if args.is_empty() {
                        return Ok(Ty::List(Box::new(Ty::List(Box::new(Ty::Any)))));
                    }
                    if args.len() != 1 {
                        return Err(format!(
                            "List.enumerate() expects 0 or 1 argument, found {}",
                            args.len()
                        ));
                    }
                    let fn_ty = self.check_expr_with_param_hints(
                        &args[0].expr,
                        vec![Ty::Int, *elem_ty.clone()],
                    )?;
                    let (params, _) = match fn_ty {
                        Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                        other => {
                            return Err(format!(
                                "List.enumerate() requires a function or closure, found {}",
                                self.display_ty(&other)
                            ));
                        }
                    };
                    if params.len() != 2 {
                        return Err(format!(
                            "List.enumerate() callback must take 2 parameters (index, value), found {}",
                            params.len()
                        ));
                    }
                    if !self.is_assignable(&params[0], &Ty::Int)
                        || !self.is_assignable(&params[1], &elem_ty)
                    {
                        return Err(format!(
                            "List.enumerate() callback parameter type mismatch: expected (int, {}), found ({}, {})",
                            self.display_ty(&elem_ty),
                            self.display_ty(&params[0]),
                            self.display_ty(&params[1])
                        ));
                    }
                    return Ok(Ty::Void);
                }
            } else if let Ty::Set(ref elem_ty) = obj_ty
                && member == "map"
            {
                if args.len() != 1 {
                    return Err(format!(
                        "Set.map() expects 1 argument, found {}",
                        args.len()
                    ));
                }
                let fn_ty =
                    self.check_expr_with_param_hints(&args[0].expr, vec![*elem_ty.clone()])?;
                let (params, ret) = match fn_ty {
                    Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                    other => {
                        return Err(format!(
                            "Set.map() requires a function or closure, found {}",
                            self.display_ty(&other)
                        ));
                    }
                };
                if params.len() != 1 {
                    return Err(format!(
                        "Set.map() callback must take 1 parameter, found {}",
                        params.len()
                    ));
                }
                if !self.is_assignable(&params[0], elem_ty) {
                    return Err(format!(
                        "Set.map() callback parameter type mismatch: expected {}, found {}",
                        self.display_ty(elem_ty),
                        self.display_ty(&params[0])
                    ));
                }
                return Ok(Ty::List(ret));
            } else if let Ty::Set(elem_ty) = &obj_ty
                && member == "addAll"
            {
                if args.len() != 1 {
                    return Err(format!(
                        "Set.addAll() expects 1 argument, found {}",
                        args.len()
                    ));
                }
                let arg_ty = self.check_expr(&args[0].expr)?;
                let valid = match &arg_ty {
                    Ty::Set(other_elem) | Ty::List(other_elem) => {
                        self.is_assignable(elem_ty, other_elem)
                    }
                    _ => false,
                };
                if !valid {
                    return Err(format!(
                        "Set.addAll() expects Set<{}> or List<{}>, found {}",
                        self.display_ty(elem_ty),
                        self.display_ty(elem_ty),
                        self.display_ty(&arg_ty)
                    ));
                }
                return Ok(Ty::Void);
            } else if let Ty::Map(ref k_ty, ref v_ty) = obj_ty
                && member == "mapValues"
            {
                if args.len() != 1 {
                    return Err(format!(
                        "Map.mapValues() expects 1 argument, found {}",
                        args.len()
                    ));
                }
                let fn_ty = self.check_expr_with_param_hints(
                    &args[0].expr,
                    vec![*k_ty.clone(), *v_ty.clone()],
                )?;
                let (params, ret) = match fn_ty {
                    Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                    other => {
                        return Err(format!(
                            "Map.mapValues() requires a function or closure, found {}",
                            self.display_ty(&other)
                        ));
                    }
                };
                if params.len() != 2 {
                    return Err(format!(
                        "Map.mapValues() callback must take 2 parameters (key, value), found {}",
                        params.len()
                    ));
                }
                if !self.is_assignable(&params[0], k_ty) || !self.is_assignable(&params[1], v_ty) {
                    return Err(format!(
                        "Map.mapValues() callback parameter type mismatch: expected ({}, {}), found ({}, {})",
                        self.display_ty(k_ty),
                        self.display_ty(v_ty),
                        self.display_ty(&params[0]),
                        self.display_ty(&params[1])
                    ));
                }
                return Ok(Ty::Map(k_ty.clone(), ret));
            } else if let Ty::Map(ref k_ty, ref v_ty) = obj_ty
                && member == "mapKeys"
            {
                if args.len() != 1 {
                    return Err(format!(
                        "Map.mapKeys() expects 1 argument, found {}",
                        args.len()
                    ));
                }
                let fn_ty = self.check_expr_with_param_hints(
                    &args[0].expr,
                    vec![*k_ty.clone(), *v_ty.clone()],
                )?;
                let (params, ret) = match fn_ty {
                    Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                    other => {
                        return Err(format!(
                            "Map.mapKeys() requires a function or closure, found {}",
                            self.display_ty(&other)
                        ));
                    }
                };
                if params.len() != 2 {
                    return Err(format!(
                        "Map.mapKeys() callback must take 2 parameters (key, value), found {}",
                        params.len()
                    ));
                }
                if !self.is_assignable(&params[0], k_ty) || !self.is_assignable(&params[1], v_ty) {
                    return Err(format!(
                        "Map.mapKeys() callback parameter type mismatch: expected ({}, {}), found ({}, {})",
                        self.display_ty(k_ty),
                        self.display_ty(v_ty),
                        self.display_ty(&params[0]),
                        self.display_ty(&params[1])
                    ));
                }
                self.validate_hashable_collection_key(&ret, "Map")?;
                return Ok(Ty::Map(ret, v_ty.clone()));
            } else if let Ty::Result(ok_ty, err_ty) = obj_ty
                && (member == "map" || member == "mapError")
            {
                let label = if member == "map" {
                    "Result.map"
                } else {
                    "Result.mapError"
                };
                if args.len() != 1 {
                    return Err(format!(
                        "{}() expects 1 argument, found {}",
                        label,
                        args.len()
                    ));
                }
                let param_hint = if member == "map" {
                    *ok_ty.clone()
                } else {
                    *err_ty.clone()
                };
                let fn_ty =
                    self.check_expr_with_param_hints(&args[0].expr, vec![param_hint.clone()])?;
                let (params, ret) = match fn_ty {
                    Ty::Function(params, ret) | Ty::Closure(params, ret) => (params, ret),
                    other => {
                        return Err(format!(
                            "{}() requires a function or closure, found {}",
                            label,
                            self.display_ty(&other)
                        ));
                    }
                };
                if params.len() != 1 {
                    return Err(format!(
                        "{}() callback must take 1 parameter, found {}",
                        label,
                        params.len()
                    ));
                }
                if !self.is_assignable(&params[0], &param_hint) {
                    return Err(format!(
                        "{}() callback parameter type mismatch: expected {}, found {}",
                        label,
                        self.display_ty(&param_hint),
                        self.display_ty(&params[0])
                    ));
                }
                return Ok(if member == "map" {
                    Ty::Result(ret, err_ty)
                } else {
                    Ty::Result(ok_ty, ret)
                });
            }
        }

        let callee_ty = if let Some(ty) = generic_instantiation {
            ty
        } else {
            let prev_direct = self.checking_direct_callee;
            self.checking_direct_callee = matches!(callee, Expr::Ident(..));
            let res = self.check_expr(callee);
            self.checking_direct_callee = prev_direct;
            res?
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

            if let Some(Ty::Function(param_tys, _)) = self.methods_env.get(&init_name).cloned() {
                let p_names = self.fn_param_names.get(&init_name).cloned();
                let p_names_slice = p_names.as_deref().map(|ns| {
                    if ns.first().map(|s| s.as_str()) == Some("self") {
                        &ns[1..]
                    } else {
                        ns
                    }
                });
                let p_defaults = self.param_has_defaults(
                    &init_name,
                    p_names
                        .as_ref()
                        .is_some_and(|ns| ns.first().map(|s| s.as_str()) == Some("self")),
                );
                self.check_named_or_positional_args(
                    args,
                    &param_tys[1..],
                    p_names_slice,
                    p_defaults.as_deref(),
                    &init_name,
                    span,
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
                            .with_span(span)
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
                                .with_span(span)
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
                            .with_span(span)
                            .with_code(ErrorCode::UnknownField),
                        );
                        return Err(format!("Unknown field '{}' in instantiation", fname));
                    }
                } else {
                    self.reporter.report(
                        Diagnostic::error("Struct instantiation requires named arguments")
                            .with_span(span)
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
                    .with_span(span)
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

            if let Some(Ty::Function(param_tys, _)) = self.methods_env.get(&init_name).cloned() {
                let p_names = self.fn_param_names.get(&init_name).cloned();
                let p_names_slice = p_names.as_deref().map(|ns| {
                    if ns.first().map(|s| s.as_str()) == Some("self") {
                        &ns[1..]
                    } else {
                        ns
                    }
                });
                let p_defaults = self.param_has_defaults(
                    &init_name,
                    p_names
                        .as_ref()
                        .is_some_and(|ns| ns.first().map(|s| s.as_str()) == Some("self")),
                );
                self.check_named_or_positional_args(
                    args,
                    &param_tys[1..],
                    p_names_slice,
                    p_defaults.as_deref(),
                    &init_name,
                    span,
                )?;
                if is_actor {
                    return Ok(Ty::Actor(id));
                } else {
                    return Ok(Ty::Class(id));
                }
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
                            .with_span(span)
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
                                .with_span(span)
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
                            .with_span(span)
                            .with_code(ErrorCode::UnknownField),
                        );
                        return Err(format!("Unknown field '{}' in instantiation", fname));
                    }
                } else {
                    self.reporter.report(
                        Diagnostic::error("Class instantiation requires named arguments")
                            .with_span(span)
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
                    .with_span(span)
                    .with_code(ErrorCode::MissingFields),
                );
                return Err(format!(
                    "Missing fields in class instantiation: {:?}",
                    def_map.keys()
                ));
            }
            if is_actor {
                return Ok(Ty::Actor(id));
            } else {
                return Ok(Ty::Class(id));
            }
        }

        if let Ty::Function(_, ret_ty) = &callee_ty
            && let Ty::Enum(enum_id) = **ret_ty
            && match callee {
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
                            .with_span(span)
                            .with_code(ErrorCode::UndefinedType),
                    );
                    return Err(format!("Undefined enum: '{}'", type_name));
                }
            };
            let mut variant_name = "";
            if let Expr::MemberAccess { member, .. } = callee {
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
                self.current_expected_ty =
                    label.as_ref().and_then(|fname| def_map.get(fname).cloned());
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
                                .with_span(span)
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
                            .with_span(span)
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
                            .with_span(span)
                            .with_code(ErrorCode::InvalidArguments),
                    );
                    return Err("Variant instantiation requires named arguments".to_string());
                }
            }
            def_map.retain(|_, ty| !matches!(ty, Ty::Optional(_)));
            if !def_map.is_empty() {
                self.reporter.report(
                    Diagnostic::error(format!(
                        "Missing fields in variant instantiation: {:?}",
                        def_map.keys()
                    ))
                    .with_span(span)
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
            let has_self_param = matches!(
                callee,
                Expr::MemberAccess { span: cspan, .. }
                    | Expr::OptionalMemberAccess { span: cspan, .. }
                    if self.resolved_dyn_methods.contains_key(cspan)
            ) || p_names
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
            let p_defaults = self.param_has_defaults(&fn_key, has_self_param);
            let is_extern_call = self.extern_fn_names.contains(&fn_key)
                || matches!(
                    callee,
                    Expr::Ident(callee_id, ..) if self.extern_fn_ids.contains(callee_id)
                );
            let is_unsafe_call = is_extern_call
                || self.unsafe_fn_names.contains(&fn_key)
                || matches!(
                    callee,
                    Expr::Ident(callee_id, ..) if self.unsafe_fn_ids.contains(callee_id)
                );
            if is_unsafe_call {
                self.require_unsafe(
                    format!(
                        "Call to {} function '{}' requires an 'unsafe' block or 'unsafe fn'",
                        if is_extern_call { "extern" } else { "unsafe" },
                        fn_key
                    ),
                    span,
                )?;
            }
            self.check_named_or_positional_args_inner(
                args,
                effective_param_tys,
                p_names_slice,
                p_defaults.as_deref(),
                (&fn_key, span, is_extern_call),
            )?;
            if self.in_actor_context
                && let Ty::Function(_, ret_ty) | Ty::Closure(_, ret_ty) = &callee_ty
                && let Ty::Future(inner_ret) = ret_ty.as_ref()
            {
                for pty in effective_param_tys {
                    if !self.is_sendable(pty) {
                        let msg = format!(
                            "Cannot pass non-Sendable type '{}' to async call '{}' from actor context",
                            self.display_ty(pty),
                            fn_key
                        );
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(span)
                                .with_hint("Spawning a fiber from an actor worker crosses threads; arguments and return values must be Sendable."),
                        );
                        return Err(msg);
                    }
                }
                if !self.is_sendable(inner_ret) {
                    let msg = format!(
                        "Async call '{}' from actor context returns non-Sendable type '{}'",
                        fn_key,
                        self.display_ty(inner_ret)
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_hint("Spawning a fiber from an actor worker crosses threads; arguments and return values must be Sendable."),
                    );
                    return Err(msg);
                }
            }
            if is_extern_call {
                for (i, arg) in args.iter().enumerate() {
                    if let Some(Ty::Closure(_, _) | Ty::Function(_, _)) = effective_param_tys.get(i)
                    {
                        let is_valid_cb = match &arg.expr {
                            Expr::Ident(arg_id, ..) => matches!(
                                self.env.get(arg_id).or_else(|| {
                                    self.resolved_global_names
                                        .get(arg_id)
                                        .and_then(|g| self.global_functions.get(g))
                                }),
                                Some(Ty::Function(_, _))
                            ),
                            Expr::Closure { captured_vars, .. } => captured_vars.is_empty(),
                            _ => false,
                        };
                        if !is_valid_cb {
                            let msg = "Only top-level functions or non-capturing closures can be passed as C function-pointer callbacks to extern fn".to_string();
                            return Err(self.report_err(
                                msg,
                                arg.expr.span(),
                                ErrorCode::InvalidArguments,
                            ));
                        }
                    }
                }
            }
        } else {
            for pace_hir::HirCallArg { expr: arg, .. } in args {
                self.check_expr(arg)?;
            }
        }
        self.function_calls.push((span, callee_ty.clone()));
        if let Ty::Function(_, ret_ty) | Ty::Closure(_, ret_ty) = callee_ty {
            return Ok(*ret_ty);
        }
        if let Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::StringBuilder | Ty::Bytes = callee_ty
        {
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

    pub(super) fn check_builtin_call_expr(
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

    fn check_expr_with_param_hints(&mut self, expr: &Expr, hints: Vec<Ty>) -> Result<Ty, String> {
        let prev = self.closure_param_hints.replace(hints);
        let res = self.check_expr(expr);
        self.closure_param_hints = prev;
        res
    }

    pub(super) fn resolve_callee_param_names(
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

    fn param_has_defaults(&self, fn_key: &str, strip_self: bool) -> Option<Vec<bool>> {
        self.fn_param_defaults.get(fn_key).map(|ds| {
            let slice = if strip_self && !ds.is_empty() {
                &ds[1..]
            } else {
                ds.as_slice()
            };
            slice.iter().map(|d| d.is_some()).collect()
        })
    }

    pub(super) fn check_named_or_positional_args(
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

    fn check_named_or_positional_args_inner(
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

pub(super) fn infer_generic_args_from_param(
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

pub(super) fn ty_to_ast_type(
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
