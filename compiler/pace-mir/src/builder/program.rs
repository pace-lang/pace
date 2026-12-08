use crate::mir::*;
use pace_hir::HirId;
use pace_ty::Ty;
use std::collections::HashMap;

use super::{tc_get_type, MirBuilder};

impl<'a> MirBuilder<'a> {
    pub fn build_program(program: &pace_hir::Program, tc: &mut pace_ty::TypeChecker) -> MirProgram {
        let mut declarations: Vec<pace_hir::Decl> = Vec::new();
        for module in program.modules.values() {
            for decl in &module.declarations {
                declarations.push(decl.clone());
            }
        }

        let mut global_fns = HashMap::new();
        for decl in declarations.iter().chain(tc.instantiated_generics.iter()) {
            if let pace_hir::Decl::Function { name, .. } = decl {
                global_fns.insert(name.to_string(), name.to_string());
            } else if let pace_hir::Decl::Struct { methods, .. } = decl {
                for method in methods {
                    if let pace_hir::Decl::Function { name, .. } = method {
                        global_fns.insert(name.to_string(), name.to_string());
                    }
                }
            } else if let pace_hir::Decl::Class { methods, .. } = decl {
                for method in methods {
                    if let pace_hir::Decl::Function { name, .. } = method {
                        global_fns.insert(name.to_string(), name.to_string());
                    }
                }
            } else if let pace_hir::Decl::Actor { methods, .. } = decl {
                for method in methods {
                    if let pace_hir::Decl::Function { name, .. } = method {
                        global_fns.insert(name.to_string(), name.to_string());
                    }
                }
            }
        }

        let mut functions = Vec::new();
        let mut extern_functions = Vec::new();
        let mut link_libs = Vec::new();
        let mut seen_links = std::collections::HashSet::new();
        for decl in declarations.iter().chain(tc.instantiated_generics.iter()) {
            for annot in decl.annotations() {
                if annot.name.as_str() == "link"
                    && let Some(args) = &annot.args
                {
                    for arg in args {
                        if let pace_hir::Expr::StringLiteral(s, _) = &arg.expr {
                            let lib = s.trim_matches('"').trim().to_string();
                            if !lib.is_empty() && seen_links.insert(lib.clone()) {
                                link_libs.push(lib);
                            }
                        }
                    }
                }
            }
            if let pace_hir::Decl::Function {
                id,
                name,
                params,
                return_type,
                is_extern: true,
                ..
            } = decl
            {
                let mangled_name = tc
                    .resolved_global_names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                let param_tys: Vec<Ty> = params
                    .iter()
                    .map(|(_, _, pty)| tc_get_type(tc, pty).unwrap_or(Ty::Int))
                    .collect();
                let ret_ty = return_type
                    .as_ref()
                    .and_then(|rty| tc_get_type(tc, rty))
                    .unwrap_or(Ty::Void);
                extern_functions.push(MirExternFunction {
                    c_name: name.to_string(),
                    mangled_name,
                    params: param_tys,
                    return_type: ret_ty,
                });
            }
        }
        let mut extern_fn_names = std::collections::HashSet::new();
        for ext in &extern_functions {
            extern_fn_names.insert(ext.mangled_name.clone());
            extern_fn_names.insert(ext.c_name.clone());
        }
        let mut global_vars = Vec::new();
        let mut main_builder = MirBuilder::new(
            global_fns.clone(),
            &tc.struct_defs,
            &tc.class_defs,
            &tc.class_vtables,
            &tc.enum_defs,
            &tc.env,
            &tc.local_types,
            &tc.named_types,
            &tc.static_fields_env,
            &tc.methods_env,
            &tc.class_parents,
            &tc.global_functions,
            &tc.global_vars,
            &tc.resolved_global_names,
        );
        main_builder.fn_param_names = tc.fn_param_names.clone();
        main_builder.fn_param_defaults = tc.fn_param_defaults.clone();
        main_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
        main_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
        main_builder.resolved_type_casts = tc.resolved_type_casts.clone();
        main_builder.resolved_member_methods = tc.resolved_member_methods.clone();
        main_builder.extern_fn_names = extern_fn_names.clone();
        let mut _main_last_local = Local(0);

        for decl in declarations.iter().chain(tc.instantiated_generics.iter()) {
            match decl {
                pace_hir::Decl::Let { id, name, value, .. }
                | pace_hir::Decl::Var { id, name, value, .. } => {
                    let global_name = tc
                        .resolved_global_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| name.to_string());
                    if let Some(val) = value {
                        let declared_ty = main_builder.local_types.get(id).cloned();
                        let prev = main_builder.current_expected_ty.take();
                        main_builder.current_expected_ty = declared_ty.clone();
                        let rval_local = main_builder.build_expr(val);
                        main_builder.current_expected_ty = prev;
                        let var_ty = declared_ty
                            .unwrap_or_else(|| main_builder.locals[rval_local.0 as usize].clone());
                        global_vars.push((global_name.clone(), var_ty.clone()));
                        let stored = main_builder.emit_global_write(global_name, &var_ty, rval_local);
                        _main_last_local = stored;
                    } else {
                        // Uninitialized global variable
                        let var_ty = main_builder
                            .local_types
                            .get(id)
                            .expect("Type not found in local_types")
                            .clone();
                        global_vars.push((global_name, var_ty));
                    }
                }
                pace_hir::Decl::Const {
                    id, name, value, ..
                } => {
                    let global_name = tc
                        .resolved_global_names
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| name.to_string());
                    let ty = tc.env.get(id).cloned().unwrap_or(Ty::Int);
                    global_vars.push((global_name.clone(), ty.clone()));
                    let prev = main_builder.current_expected_ty.take();
                    main_builder.current_expected_ty = Some(ty.clone());
                    let rval_local = main_builder.build_expr(value);
                    main_builder.current_expected_ty = prev;
                    main_builder.emit_global_write(global_name, &ty, rval_local);
                }
                pace_hir::Decl::Struct {
                    id,
                    name,
                    static_fields,
                    const_fields,
                    methods,
                    generic_params,
                    ..
                }
                | pace_hir::Decl::Class {
                    id,
                    name,
                    methods,
                    static_fields,
                    const_fields,
                    generic_params,
                    ..
                } => {
                    let mut mangled_name = name.to_string();
                    for (k, &(tid, _)) in &tc.named_types {
                        if tid == *id {
                            mangled_name = k.clone();
                            break;
                        }
                    }
                    if generic_params.is_some() {
                        continue;
                    }

                    for pace_hir::HirStaticFieldDef {
                        name: sf_name,
                        ty: sf_ty,
                        value: sf_expr,
                        ..
                    } in static_fields
                    {
                        let global_name = format!("{}_{}", mangled_name, sf_name);
                        let ty = tc_get_type(tc, &sf_ty).unwrap_or(Ty::Int);
                        global_vars.push((global_name.clone(), ty.clone()));

                        let prev = main_builder.current_expected_ty.take();
                        main_builder.current_expected_ty = Some(ty.clone());
                        let rval_local = main_builder.build_expr(&sf_expr);
                        main_builder.current_expected_ty = prev;
                        main_builder.emit_global_write(global_name, &ty, rval_local);
                    }
                    for pace_hir::HirConstFieldDef {
                        name: cf_name,
                        ty: cf_ty,
                        value: cf_expr,
                        ..
                    } in const_fields
                    {
                        let global_name = format!("{}_{}", mangled_name, cf_name);
                        let ty = tc_get_type(tc, &cf_ty).unwrap_or(Ty::Int);
                        global_vars.push((global_name.clone(), ty.clone()));

                        let prev = main_builder.current_expected_ty.take();
                        main_builder.current_expected_ty = Some(ty.clone());
                        let rval_local = main_builder.build_expr(&cf_expr);
                        main_builder.current_expected_ty = prev;
                        main_builder.emit_global_write(global_name, &ty, rval_local);
                    }
                    for method in methods {
                        if let pace_hir::Decl::Function {
                            name,
                            id: func_id,
                            params,
                            return_type,
                            body,
                            is_async,
                            ..
                        } = method
                        {
                            let mut fn_builder = MirBuilder::new(
                                global_fns.clone(),
                                &tc.struct_defs,
                                &tc.class_defs,
                                &tc.class_vtables,
                                &tc.enum_defs,
                                &tc.env,
                                &tc.local_types,
                                &tc.named_types,
                                &tc.static_fields_env,
                                &tc.methods_env,
                                &tc.class_parents,
                                &tc.global_functions,
                                &tc.global_vars,
                                &tc.resolved_global_names,
                            );
                            fn_builder.fn_param_names = tc.fn_param_names.clone();
                    fn_builder.fn_param_defaults = tc.fn_param_defaults.clone();
                            fn_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
                            fn_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
                            fn_builder.resolved_type_casts = tc.resolved_type_casts.clone();
                            fn_builder.resolved_member_methods = tc.resolved_member_methods.clone();
                            fn_builder.extern_fn_names = extern_fn_names.clone();
                            let mut mir_params = Vec::new();
                            for (param_id, param_name, _pty) in params {
                                let ty = tc.local_types.get(param_id).cloned().unwrap_or(Ty::Int);
                                let local = fn_builder.new_local(ty);
                                if param_name == "self" {
                                    fn_builder.current_self_local = Some(local);
                                }
                                fn_builder.hir_to_local.insert(*param_id, local);
                                mir_params.push(local);
                            }

                            let ret_ty = if let Some(rty) = return_type {
                                tc_get_type(tc, rty).unwrap_or(Ty::Void)
                            } else {
                                Ty::Void
                            };
                            collect_captured_vars_in_block(body, &mut fn_builder.captured_vars_in_scope);
                            fn_builder.current_return_ty = Some(ret_ty.clone());
                            fn_builder.build_block(body);
                            let extracted_closures = std::mem::take(&mut fn_builder.closure_functions);
                            let fn_body = fn_builder.finish(&mir_params, &ret_ty);

                            functions.push(MirFunction {
                                name: tc.resolved_global_names.get(func_id).unwrap_or(&name.to_string()).clone(),
                                params: mir_params,
                                return_type: ret_ty,
                                is_async: *is_async,
                                is_inline: method.has_annotation("inline"),
                                env_layout: None,
                                body: fn_body,
                            });
                            functions.extend(extracted_closures);
                        }
                    }
                }
                pace_hir::Decl::Expr(expr, _) => {
                    let rval_local = main_builder.build_expr(expr);
                    _main_last_local = rval_local;
                }
                pace_hir::Decl::Function {
                    name,
                    id: func_id,
                    params,
                    return_type,
                    body,
                    generic_params,
                    is_async,
                    is_extern,
                    annotations,
                    ..
                } => {
                    if generic_params.is_some() || *is_extern {
                        continue;
                    }
                    let fn_is_inline = annotations.iter().any(|a| a.name.as_str() == "inline");
                    let mut fn_builder = MirBuilder::new(
                        global_fns.clone(),
                        &tc.struct_defs,
                        &tc.class_defs,
                        &tc.class_vtables,
                        &tc.enum_defs,
                        &tc.env,
                        &tc.local_types,
                        &tc.named_types,
                        &tc.static_fields_env,
                        &tc.methods_env,
                        &tc.class_parents,
                        &tc.global_functions,
                        &tc.global_vars,
                        &tc.resolved_global_names,
                    );
                    fn_builder.fn_param_names = tc.fn_param_names.clone();
                    fn_builder.fn_param_defaults = tc.fn_param_defaults.clone();
                    fn_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
                            fn_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
                            fn_builder.resolved_type_casts = tc.resolved_type_casts.clone();
                            fn_builder.resolved_member_methods = tc.resolved_member_methods.clone();
                    fn_builder.extern_fn_names = extern_fn_names.clone();
                    let mut mir_params = Vec::new();
                    for (param_id, param_name, _pty) in params {
                        let ty = tc.local_types.get(param_id).cloned().unwrap_or(Ty::Int);
                        let local = fn_builder.new_local(ty);
                        if param_name == "self" {
                            fn_builder.current_self_local = Some(local);
                        }
                        fn_builder.hir_to_local.insert(*param_id, local);
                        mir_params.push(local);
                    }

                    let ret_ty = if let Some(Ty::Function(_, ret)) = tc
                        .env
                        .get(func_id)
                        .or_else(|| tc.methods_env.get(&name.to_string()))
                    {
                        *ret.clone()
                    } else if let Some(rty) = return_type {
                        tc_get_type(tc, rty).unwrap_or(Ty::Void)
                    } else {
                        Ty::Void
                    };
                    collect_captured_vars_in_block(body, &mut fn_builder.captured_vars_in_scope);
                    fn_builder.current_return_ty = Some(ret_ty.clone());
                    fn_builder.build_block(body);
                    let extracted_closures = std::mem::take(&mut fn_builder.closure_functions);
                    let fn_body = fn_builder.finish(&mir_params, &ret_ty);
                    functions.push(MirFunction {
                        name: tc
                            .resolved_global_names
                            .get(func_id)
                            .cloned()
                            .unwrap_or_else(|| name.to_string()),
                        params: mir_params,
                        return_type: ret_ty,
                        is_async: *is_async,
                        is_inline: fn_is_inline,
                        env_layout: None,
                        body: fn_body,
                    });
                    functions.extend(extracted_closures);
                }
                pace_hir::Decl::Enum { .. } | pace_hir::Decl::TypeAlias { .. } => {}

                pace_hir::Decl::Actor {
                    id: _,
                    name: _,
                    methods,
                    generic_params,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }

                    for method in methods {
                        if let pace_hir::Decl::Function {
                            name,
                            id: func_id,
                            params,
                            return_type: _,
                            body,
                            is_async,
                            ..
                        } = method
                        {
                            let mut builder = MirBuilder::new(
                                global_fns.clone(),
                                &tc.struct_defs,
                                &tc.class_defs,
                                &tc.class_vtables,
                                &tc.enum_defs,
                                &tc.env,
                                &tc.local_types,
                                &tc.named_types,
                                &tc.static_fields_env,
                                &tc.methods_env,
                                &tc.class_parents,
                                &tc.global_functions,
                                &tc.global_vars,
                                &tc.resolved_global_names,
                            );
                            builder.fn_param_names = tc.fn_param_names.clone();
                            builder.fn_param_defaults = tc.fn_param_defaults.clone();
                            builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
                            builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
                            builder.resolved_type_casts = tc.resolved_type_casts.clone();
                            builder.resolved_member_methods = tc.resolved_member_methods.clone();
                            builder.extern_fn_names = extern_fn_names.clone();
                            
                            let mut mir_params = Vec::new();
                            for (p_id, param_name, _pty) in params {
                                let param_ty = tc.local_types.get(p_id).cloned().unwrap_or(Ty::Int);
                                let param_local = builder.new_local(param_ty);
                                if param_name == "self" {
                                    builder.current_self_local = Some(param_local);
                                }
                                builder.hir_to_local.insert(*p_id, param_local);
                                mir_params.push(param_local);
                            }
                            
                            let ret_ty = match tc.env.get(func_id) {
                                Some(Ty::Function(_, r)) => *r.clone(),
                                _ => Ty::Void,
                            };
                            builder.build_block(body);
                            let extracted_closures = std::mem::take(&mut builder.closure_functions);
                            let fn_body = builder.finish(&mir_params, &ret_ty);
                            
                            functions.push(MirFunction {
                                name: tc.resolved_global_names.get(func_id).unwrap_or(&name.to_string()).clone(),
                                params: mir_params,
                                return_type: ret_ty,
                                env_layout: None,
                                body: MirBody {
                                    locals: fn_body.locals,
                                    blocks: fn_body.blocks,
                                },
                                is_async: *is_async,
                                is_inline: method.has_annotation("inline"),
                            });
                            functions.extend(extracted_closures);
                        }
                    }
                }

                pace_hir::Decl::Trait { .. } => {}
                pace_hir::Decl::Import { .. } => {}
            }
        }
        
        let extracted_closures = std::mem::take(&mut main_builder.closure_functions);
        functions.extend(extracted_closures);

        let mut resolved_enum_defs = std::collections::HashMap::new();
        for (id, variants) in &tc.enum_defs {
            let mut res_variants = Vec::new();
            for v in variants {
                let res_fields = v.fields.as_ref().map(|fields| {
                    fields
                        .iter()
                        .map(|(name, ty)| {
                            (name.to_string(), tc_get_type(tc, ty).unwrap_or(Ty::Int))
                        })
                        .collect()
                });
                res_variants.push((v.name.to_string(), res_fields));
            }
            resolved_enum_defs.insert(*id, res_variants);
        }

        let mut actor_defs = std::collections::HashSet::new();
        for (_, &(tid, kind)) in &tc.named_types {
            if kind == 3 {
                actor_defs.insert(tid);
            }
        }

        MirProgram {
            functions,
            extern_functions,
            link_libs,
            main_body: main_builder.finish(&[], &Ty::Void),
            struct_defs: tc.struct_defs.clone(),
            class_defs: tc.class_defs.clone(),
            class_parents: tc.class_parents.clone(),
            actor_defs,
            class_vtables: tc.class_vtables.clone(),
            enum_defs: resolved_enum_defs,
            global_vars,
        }
    }
}


fn collect_captured_vars_in_block(
    block: &pace_hir::Block,
    out: &mut std::collections::HashSet<HirId>,
) {
    let mut captured = std::collections::HashSet::new();
    let mut mutated = std::collections::HashSet::new();
    collect_captures_and_mutations_in_block(block, &mut captured, &mut mutated);
    // Only heap-box captured variables that are actually reassigned; read-only
    // captured `var`s can be captured by value without BoxNew/BoxGet overhead.
    out.extend(captured.intersection(&mutated).copied());
}

fn collect_captures_and_mutations_in_block(
    block: &pace_hir::Block,
    captured: &mut std::collections::HashSet<HirId>,
    mutated: &mut std::collections::HashSet<HirId>,
) {
    for stmt in &block.statements {
        match stmt {
            pace_hir::Stmt::Let { value, .. } | pace_hir::Stmt::Var { value, .. } => {
                if let Some(v) = value {
                    collect_captures_and_mutations_in_expr(v, captured, mutated);
                }
            }
            pace_hir::Stmt::ExprStmt(e, _) => {
                collect_captures_and_mutations_in_expr(e, captured, mutated)
            }
            pace_hir::Stmt::Return(Some(e), _) => {
                collect_captures_and_mutations_in_expr(e, captured, mutated)
            }
            pace_hir::Stmt::Return(None, _)
            | pace_hir::Stmt::Break(_)
            | pace_hir::Stmt::Continue(_) => {}
        }
    }
}

fn collect_captures_and_mutations_in_expr(
    expr: &pace_hir::Expr,
    out: &mut std::collections::HashSet<HirId>,
    mutated: &mut std::collections::HashSet<HirId>,
) {
    match expr {
        pace_hir::Expr::Closure {
            captured_vars,
            body,
            ..
        } => {
            out.extend(captured_vars.iter().copied());
            match body {
                pace_hir::ClosureBody::Expr(e) => {
                    collect_captures_and_mutations_in_expr(e, out, mutated)
                }
                pace_hir::ClosureBody::Block(b) => {
                    collect_captures_and_mutations_in_block(b, out, mutated)
                }
            }
        }
        pace_hir::Expr::InterpolatedString(parts, _) => {
            for p in parts {
                collect_captures_and_mutations_in_expr(p, out, mutated);
            }
        }
        pace_hir::Expr::Binary { left, right, .. } => {
            collect_captures_and_mutations_in_expr(left, out, mutated);
            collect_captures_and_mutations_in_expr(right, out, mutated);
        }
        pace_hir::Expr::MemberAccess { object, .. }
        | pace_hir::Expr::OptionalMemberAccess { object, .. } => {
            collect_captures_and_mutations_in_expr(object, out, mutated);
        }
        pace_hir::Expr::Call { callee, args, .. } => {
            collect_captures_and_mutations_in_expr(callee, out, mutated);
            for a in args {
                collect_captures_and_mutations_in_expr(&a.expr, out, mutated);
            }
        }
        pace_hir::Expr::BuiltinCall(_, args, _)
        | pace_hir::Expr::ListLiteral(args, _)
        | pace_hir::Expr::SetLiteral(args, _) => {
            for a in args {
                collect_captures_and_mutations_in_expr(a, out, mutated);
            }
        }
        pace_hir::Expr::MapLiteral(entries, _) => {
            for (k, v) in entries {
                collect_captures_and_mutations_in_expr(k, out, mutated);
                collect_captures_and_mutations_in_expr(v, out, mutated);
            }
        }
        pace_hir::Expr::If {
            cond,
            then_block,
            else_block,
            ..
        } => {
            collect_captures_and_mutations_in_expr(cond, out, mutated);
            collect_captures_and_mutations_in_block(then_block, out, mutated);
            if let Some(eb) = else_block {
                collect_captures_and_mutations_in_block(eb, out, mutated);
            }
        }
        pace_hir::Expr::While { cond, body, .. } => {
            collect_captures_and_mutations_in_expr(cond, out, mutated);
            collect_captures_and_mutations_in_block(body, out, mutated);
        }
        pace_hir::Expr::Assign { target, value, .. }
        | pace_hir::Expr::CompoundAssign { target, value, .. } => {
            if let pace_hir::Expr::Ident(id, _, _, _) = &**target {
                mutated.insert(*id);
            }
            collect_captures_and_mutations_in_expr(target, out, mutated);
            collect_captures_and_mutations_in_expr(value, out, mutated);
        }
        pace_hir::Expr::Index {
            target,
            index: value,
            ..
        }
        | pace_hir::Expr::OptionalIndex {
            target,
            index: value,
            ..
        } => {
            collect_captures_and_mutations_in_expr(target, out, mutated);
            collect_captures_and_mutations_in_expr(value, out, mutated);
        }
        pace_hir::Expr::Match { subject, arms, .. } => {
            collect_captures_and_mutations_in_expr(subject, out, mutated);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_captures_and_mutations_in_expr(g, out, mutated);
                }
                match &arm.body {
                    pace_hir::MatchBody::Expr(e) => {
                        collect_captures_and_mutations_in_expr(e, out, mutated)
                    }
                    pace_hir::MatchBody::Block(b) => {
                        collect_captures_and_mutations_in_block(b, out, mutated)
                    }
                }
            }
        }
        pace_hir::Expr::Await(inner, _)
        | pace_hir::Expr::Try(inner, _)
        | pace_hir::Expr::ForceUnwrap(inner, _)
        | pace_hir::Expr::Unary { expr: inner, .. } => {
            collect_captures_and_mutations_in_expr(inner, out, mutated);
        }
        pace_hir::Expr::Catch { expr, body, .. } => {
            collect_captures_and_mutations_in_expr(expr, out, mutated);
            match body {
                pace_hir::CatchBody::Expr(e) => {
                    collect_captures_and_mutations_in_expr(e, out, mutated)
                }
                pace_hir::CatchBody::Block(b) => {
                    collect_captures_and_mutations_in_block(b, out, mutated)
                }
            }
        }
        pace_hir::Expr::Is { expr, .. } | pace_hir::Expr::AsOpt { expr, .. } => {
            collect_captures_and_mutations_in_expr(expr, out, mutated)
        }
        pace_hir::Expr::IntLiteral(_, _)
        | pace_hir::Expr::FloatLiteral(_, _)
        | pace_hir::Expr::BoolLiteral(_, _)
        | pace_hir::Expr::StringLiteral(_, _)
        | pace_hir::Expr::Null(_)
        | pace_hir::Expr::Ident(_, _, _, _)
        | pace_hir::Expr::Super(_) => {}
    }
}
