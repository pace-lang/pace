use crate::mir::*;
use pace_hir::HirId;
use pace_ty::Ty;
use std::collections::HashMap;

use super::{MirBuilder, MirTypeEnv, tc_get_type, tc_get_type_in};

impl<'a> MirBuilder<'a> {
    pub fn build_program(program: &pace_hir::Program, tc: &mut pace_ty::TypeChecker) -> MirProgram {
        Self::build_program_with_package_version(program, tc, None)
    }

    pub fn build_program_with_package_version(
        program: &pace_hir::Program,
        tc: &mut pace_ty::TypeChecker,
        package_version: Option<String>,
    ) -> MirProgram {
        let pkg_ver = package_version
            .or_else(|| std::env::var("PACE_PKG_VERSION").ok())
            .unwrap_or_default();
        let mut file_id_to_module: HashMap<pace_span::FileId, String> = HashMap::new();
        let mut decl_with_modules: Vec<(String, pace_hir::Decl)> = Vec::new();
        let mut seen_modules = std::collections::HashSet::new();
        for mod_sym in &program.module_order {
            if let Some(module) = program.modules.get(mod_sym) {
                seen_modules.insert(*mod_sym);
                let mod_name = module.name.to_string();
                file_id_to_module
                    .entry(module.file_id)
                    .or_insert_with(|| mod_name.clone());
                for decl in &module.declarations {
                    decl_with_modules.push((mod_name.clone(), decl.clone()));
                }
            }
        }
        for (mod_sym, module) in &program.modules {
            if !seen_modules.contains(mod_sym) {
                let mod_name = module.name.to_string();
                file_id_to_module
                    .entry(module.file_id)
                    .or_insert_with(|| mod_name.clone());
                for decl in &module.declarations {
                    decl_with_modules.push((mod_name.clone(), decl.clone()));
                }
            }
        }
        let mut declarations: Vec<pace_hir::Decl> =
            decl_with_modules.iter().map(|(_, d)| d.clone()).collect();
        for decl in &tc.instantiated_generics {
            let mod_name = file_id_to_module
                .get(&decl.span().file_id)
                .cloned()
                .unwrap_or_else(|| "__generics".to_string());
            decl_with_modules.push((mod_name, decl.clone()));
            declarations.push(decl.clone());
        }

        let mut global_fns = HashMap::new();
        for (_mod_name, decl) in &decl_with_modules {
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
        let mut extern_consts = Vec::new();
        let mut link_libs = Vec::new();
        let mut seen_links = std::collections::HashSet::new();
        for (mod_name, decl) in &decl_with_modules {
            for annot in decl.annotations() {
                if annot.name.as_str() == "link"
                    && let Some(args) = &annot.args
                {
                    for arg in args {
                        if let pace_hir::Expr::StringLiteral(s, _) = &arg.expr {
                            let val = s.trim_matches('"').trim();
                            if val.is_empty() {
                                continue;
                            }
                            let lib = if arg
                                .label
                                .as_ref()
                                .is_some_and(|l| l.as_str() == "framework")
                            {
                                format!("framework:{}", val)
                            } else {
                                val.to_string()
                            };
                            if seen_links.insert(lib.clone()) {
                                link_libs.push(lib);
                            }
                        }
                    }
                }
            }
            let decl_header = decl
                .annotations()
                .iter()
                .find(|a| a.name.as_str() == "header")
                .and_then(|a| a.args.as_ref())
                .and_then(|args| args.first())
                .and_then(|arg| match &arg.expr {
                    pace_hir::Expr::StringLiteral(s, _) => {
                        let h = s.trim_matches('"').trim().to_string();
                        if h.is_empty() { None } else { Some(h) }
                    }
                    _ => None,
                });
            let decl_cname = decl
                .annotations()
                .iter()
                .find(|a| a.name.as_str() == "cname")
                .and_then(|a| a.args.as_ref())
                .and_then(|args| args.first())
                .and_then(|arg| match &arg.expr {
                    pace_hir::Expr::StringLiteral(s, _) => {
                        let c = s.trim_matches('"').trim().to_string();
                        if c.is_empty() { None } else { Some(c) }
                    }
                    _ => None,
                });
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
                    .map(|(_, _, pty)| tc_get_type_in(tc, mod_name, pty).unwrap_or(Ty::Int))
                    .collect();
                let ret_ty = return_type
                    .as_ref()
                    .and_then(|rty| tc_get_type_in(tc, mod_name, rty))
                    .unwrap_or(Ty::Void);
                extern_functions.push(MirExternFunction {
                    c_name: decl_cname.clone().unwrap_or_else(|| name.to_string()),
                    mangled_name,
                    params: param_tys,
                    return_type: ret_ty,
                    header: decl_header.clone(),
                });
            }
            if let pace_hir::Decl::ExternConst { id, name, .. } = decl {
                let mangled_name = tc
                    .resolved_global_names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                let ty = tc.env.get(id).cloned().unwrap_or(Ty::Int);
                extern_consts.push(MirExternConst {
                    c_name: decl_cname.unwrap_or_else(|| name.to_string()),
                    mangled_name,
                    ty,
                    header: decl_header,
                });
            }
        }
        let mut extern_fn_names = std::collections::HashSet::new();
        for ext in &extern_functions {
            extern_fn_names.insert(ext.mangled_name.clone());
            extern_fn_names.insert(ext.c_name.clone());
        }
        let mut global_vars = Vec::new();
        let mut function_modules: HashMap<String, String> = HashMap::new();
        let mut function_spans: HashMap<String, pace_span::Span> = HashMap::new();
        let mut main_builder = MirBuilder::new(global_fns.clone(), MirTypeEnv::from_tc(tc));
        main_builder.package_version = pkg_ver.clone();
        main_builder.fn_param_names = tc.fn_param_names.clone();
        main_builder.fn_param_defaults = tc.fn_param_defaults.clone();
        main_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
        main_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
        main_builder.resolved_type_casts = tc.resolved_type_casts.clone();
        main_builder.resolved_member_methods = tc.resolved_member_methods.clone();
        main_builder.resolved_extension_wrappers = tc.resolved_extension_wrappers.clone();
        main_builder.extern_fn_names = extern_fn_names.clone();
        let mut _main_last_local = Local(0);

        for (mod_name, decl) in &decl_with_modules {
            match decl {
                pace_hir::Decl::Let {
                    id, name, value, ..
                }
                | pace_hir::Decl::Var {
                    id, name, value, ..
                } => {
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
                        let stored =
                            main_builder.emit_global_write(global_name, &var_ty, rval_local);
                        _main_last_local = stored;
                    } else {
                        // Uninitialized global variable
                        let var_ty =
                            main_builder
                                .local_types
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| {
                                    eprintln!(
                                        "ICE: global variable type missing in local_types for {:?}",
                                        id
                                    );
                                    Ty::Any
                                });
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
                        let ty = tc_get_type_in(tc, mod_name, sf_ty).unwrap_or(Ty::Int);
                        global_vars.push((global_name.clone(), ty.clone()));

                        let prev = main_builder.current_expected_ty.take();
                        main_builder.current_expected_ty = Some(ty.clone());
                        let rval_local = main_builder.build_expr(sf_expr);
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
                        let ty = tc_get_type_in(tc, mod_name, cf_ty).unwrap_or(Ty::Int);
                        global_vars.push((global_name.clone(), ty.clone()));

                        let prev = main_builder.current_expected_ty.take();
                        main_builder.current_expected_ty = Some(ty.clone());
                        let rval_local = main_builder.build_expr(cf_expr);
                        main_builder.current_expected_ty = prev;
                        main_builder.emit_global_write(global_name, &ty, rval_local);
                    }
                    for method in methods {
                        if let pace_hir::Decl::Function {
                            name,
                            id: func_id,
                            generic_params: m_gps,
                            params,
                            return_type,
                            body,
                            is_async,
                            ..
                        } = method
                        {
                            if m_gps.is_some() {
                                continue;
                            }
                            let mut fn_builder =
                                MirBuilder::new(global_fns.clone(), MirTypeEnv::from_tc(tc));
                            fn_builder.fn_param_names = tc.fn_param_names.clone();
                            fn_builder.fn_param_defaults = tc.fn_param_defaults.clone();
                            fn_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
                            fn_builder.resolved_extension_wrappers =
                                tc.resolved_extension_wrappers.clone();
                            fn_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
                            fn_builder.resolved_type_casts = tc.resolved_type_casts.clone();
                            fn_builder.resolved_member_methods = tc.resolved_member_methods.clone();
                            fn_builder.resolved_extension_wrappers =
                                tc.resolved_extension_wrappers.clone();
                            fn_builder.extern_fn_names = extern_fn_names.clone();
                            fn_builder.package_version = pkg_ver.clone();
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
                                tc_get_type_in(tc, mod_name, rty).unwrap_or(Ty::Void)
                            } else {
                                Ty::Void
                            };
                            collect_captured_vars_in_block(
                                body,
                                &mut fn_builder.captured_vars_in_scope,
                            );
                            fn_builder.current_return_ty = Some(ret_ty.clone());
                            fn_builder.build_block(body);
                            let extracted_closures =
                                std::mem::take(&mut fn_builder.closure_functions);
                            let fn_body = fn_builder.finish(&mir_params, &ret_ty);

                            let fn_span = method.span();
                            let fn_name = tc
                                .resolved_global_names
                                .get(func_id)
                                .unwrap_or(&name.to_string())
                                .clone();
                            function_modules.insert(fn_name.clone(), mod_name.clone());
                            if fn_span != pace_span::Span::DUMMY {
                                function_spans.insert(fn_name.clone(), fn_span);
                            }
                            for c in &extracted_closures {
                                function_modules.insert(c.name.clone(), mod_name.clone());
                                if fn_span != pace_span::Span::DUMMY {
                                    function_spans.insert(c.name.clone(), fn_span);
                                }
                            }
                            functions.push(MirFunction {
                                name: fn_name,
                                params: mir_params,
                                return_type: ret_ty,
                                is_async: *is_async,
                                is_actor_method: false,
                                is_inline: method.has_annotation("inline"),
                                env_layout: None,
                                body: fn_body,
                            });
                            functions.extend(extracted_closures);
                        }
                    }
                }
                pace_hir::Decl::Expr(expr, span) => {
                    if *span != pace_span::Span::DUMMY {
                        main_builder.push_stmt(Statement::Line(*span));
                    }
                    let rval_local = main_builder.build_expr(expr);
                    _main_last_local = rval_local;
                }
                pace_hir::Decl::Function {
                    generic_params,
                    is_extern,
                    ..
                } => {
                    if generic_params.is_some() || *is_extern {
                        continue;
                    }
                    lower_hir_function(
                        decl,
                        mod_name,
                        tc,
                        &global_fns,
                        &extern_fn_names,
                        &pkg_ver,
                        false,
                        &mut functions,
                        &mut function_modules,
                        &mut function_spans,
                    );
                }
                pace_hir::Decl::Enum { .. } | pace_hir::Decl::TypeAlias { .. } => {}

                pace_hir::Decl::Actor {
                    id: _,
                    name: _,
                    methods,
                    generic_params,
                    ..
                }
                | pace_hir::Decl::Extension {
                    id: _,
                    name: _,
                    methods,
                    generic_params,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let is_actor_method = matches!(decl, pace_hir::Decl::Actor { .. });
                    for method in methods {
                        lower_hir_function(
                            method,
                            mod_name,
                            tc,
                            &global_fns,
                            &extern_fn_names,
                            &pkg_ver,
                            is_actor_method,
                            &mut functions,
                            &mut function_modules,
                            &mut function_spans,
                        );
                    }
                }

                pace_hir::Decl::Trait { .. } => {}
                pace_hir::Decl::Import { .. } => {}
                pace_hir::Decl::ExternConst { .. } => {}
            }
        }

        let extracted_closures = std::mem::take(&mut main_builder.closure_functions);
        functions.extend(extracted_closures);

        let mut resolved_enum_defs = std::collections::HashMap::new();
        for (id, variants) in &tc.enum_defs {
            let enum_mod = super::module_name_for_id(&tc.resolved_global_names, *id);
            let enum_prefix = super::module_prefix_for_id(&tc.resolved_global_names, *id);
            let mut res_variants = Vec::new();
            for v in variants {
                let res_fields = v.fields.as_ref().map(|fields| {
                    fields
                        .iter()
                        .map(|(name, ty)| {
                            let resolved = enum_mod
                                .and_then(|m| tc.get_type_in_module(m, ty).ok())
                                .or_else(|| {
                                    super::resolve_ast_type_in_prefix(
                                        &tc.named_types,
                                        enum_prefix,
                                        ty,
                                    )
                                })
                                .or_else(|| tc_get_type(tc, ty))
                                .unwrap_or(Ty::Int);
                            (name.to_string(), resolved)
                        })
                        .collect()
                });
                res_variants.push((v.name.to_string(), res_fields));
            }
            resolved_enum_defs.insert(*id, res_variants);
        }

        let mut actor_defs = std::collections::HashSet::new();
        for &(tid, kind) in tc.named_types.values() {
            if kind == 3 {
                actor_defs.insert(tid);
            }
        }

        let mut trait_vtables = std::collections::HashMap::new();
        for (&trait_id, methods) in &tc.trait_methods {
            trait_vtables.insert(trait_id, methods.iter().map(|(_, ty)| ty.clone()).collect());
        }

        let mut trait_impls = Vec::new();
        for (&type_id, trait_ids) in &tc.type_trait_ids {
            let mut type_mangled = None;
            let mut concrete_ty = None;
            for (name, &(nid, kind)) in &tc.named_types {
                if nid == type_id {
                    type_mangled = Some(name.clone());
                    concrete_ty = Some(match kind {
                        0 => Ty::Struct(nid),
                        1 => Ty::Class(nid),
                        2 => Ty::Enum(nid),
                        3 => Ty::Actor(nid),
                        _ => Ty::Struct(nid),
                    });
                    break;
                }
            }
            if let (Some(tm), Some(cty)) = (type_mangled, concrete_ty) {
                for &trait_id in trait_ids {
                    if let Some(methods) = tc.trait_methods.get(&trait_id) {
                        let trait_mangled = tc
                            .trait_id_to_name
                            .get(&trait_id)
                            .cloned()
                            .unwrap_or_default();
                        let impl_names: Vec<String> = methods
                            .iter()
                            .map(|(mname, _)| {
                                let specific = format!("{}_{}", tm, mname);
                                if tc.methods_env.contains_key(&specific) {
                                    specific
                                } else {
                                    format!("{}_{}", trait_mangled, mname)
                                }
                            })
                            .collect();
                        trait_impls.push((cty.clone(), trait_id, impl_names));
                    }
                }
            }
        }

        for ext in &tc.extensions {
            let Some(cty) = &ext.resolved_target_ty else {
                continue;
            };
            for trait_name in &ext.with_traits {
                let resolved_trait_name = tc
                    .module_scopes
                    .get(&ext.module_name)
                    .and_then(|s| s.visible_symbols.get(trait_name))
                    .cloned()
                    .unwrap_or_else(|| trait_name.clone());
                let trait_entry = tc
                    .trait_id_to_name
                    .iter()
                    .find(|(_, tm)| *tm == &resolved_trait_name || *tm == trait_name)
                    .map(|(id, tm)| (*id, tm.clone()));
                let Some((trait_id, trait_mangled)) = trait_entry else {
                    continue;
                };
                if trait_impls.iter().any(|(existing_ty, existing_tid, _)| {
                    existing_ty == cty && *existing_tid == trait_id
                }) {
                    continue;
                }
                if let Some(methods) = tc.trait_methods.get(&trait_id) {
                    let impl_names: Vec<String> = methods
                        .iter()
                        .map(|(mname, _)| {
                            ext.methods
                                .iter()
                                .find(|m| !m.is_static && m.short_name == *mname)
                                .map(|m| m.mangled_fn_name.clone())
                                .unwrap_or_else(|| format!("{}_{}", trait_mangled, mname))
                        })
                        .collect();
                    trait_impls.push((cty.clone(), trait_id, impl_names));
                }
            }
        }

        MirProgram {
            functions,
            extern_functions,
            extern_consts,
            link_libs,
            main_body: main_builder.finish(&[], &Ty::Void),
            struct_defs: tc.struct_defs.clone(),
            class_defs: tc.class_defs.clone(),
            class_parents: tc.class_parents.clone(),
            actor_defs,
            class_vtables: tc.class_vtables.clone(),
            trait_vtables,
            trait_impls,
            enum_defs: resolved_enum_defs,
            type_layouts: tc.type_layouts.clone(),
            global_vars,
            function_modules,
            function_spans,
            thread_local_locals: HashMap::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_hir_function(
    decl: &pace_hir::Decl,
    mod_name: &str,
    tc: &pace_ty::TypeChecker,
    global_fns: &HashMap<String, String>,
    extern_fn_names: &std::collections::HashSet<String>,
    pkg_ver: &str,
    is_actor_method: bool,
    functions: &mut Vec<MirFunction>,
    function_modules: &mut HashMap<String, String>,
    function_spans: &mut HashMap<String, pace_span::Span>,
) {
    let pace_hir::Decl::Function {
        name,
        id: func_id,
        generic_params,
        params,
        return_type,
        body,
        is_async,
        annotations,
        ..
    } = decl
    else {
        return;
    };
    if generic_params.is_some() {
        return;
    }

    let fn_is_inline = annotations.iter().any(|a| a.name.as_str() == "inline");
    let mut fn_builder = MirBuilder::new(global_fns.clone(), MirTypeEnv::from_tc(tc));
    fn_builder.fn_param_names = tc.fn_param_names.clone();
    fn_builder.fn_param_defaults = tc.fn_param_defaults.clone();
    fn_builder.narrowed_ident_spans = tc.narrowed_ident_spans.clone();
    fn_builder.resolved_extension_wrappers = tc.resolved_extension_wrappers.clone();
    fn_builder.narrowed_ident_types = tc.narrowed_ident_types.clone();
    fn_builder.resolved_type_casts = tc.resolved_type_casts.clone();
    fn_builder.resolved_member_methods = tc.resolved_member_methods.clone();
    fn_builder.extern_fn_names = extern_fn_names.clone();
    fn_builder.package_version = pkg_ver.to_string();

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
        tc_get_type_in(tc, mod_name, rty).unwrap_or(Ty::Void)
    } else {
        Ty::Void
    };

    collect_captured_vars_in_block(body, &mut fn_builder.captured_vars_in_scope);
    fn_builder.current_return_ty = Some(ret_ty.clone());
    fn_builder.build_block(body);
    let extracted_closures = std::mem::take(&mut fn_builder.closure_functions);
    let fn_body = fn_builder.finish(&mir_params, &ret_ty);
    let fn_span = decl.span();
    let fn_name = tc
        .resolved_global_names
        .get(func_id)
        .cloned()
        .unwrap_or_else(|| name.to_string());
    function_modules.insert(fn_name.clone(), mod_name.to_string());
    if fn_span != pace_span::Span::DUMMY {
        function_spans.insert(fn_name.clone(), fn_span);
    }
    for c in &extracted_closures {
        function_modules.insert(c.name.clone(), mod_name.to_string());
        if fn_span != pace_span::Span::DUMMY {
            function_spans.insert(c.name.clone(), fn_span);
        }
    }
    functions.push(MirFunction {
        name: fn_name,
        params: mir_params,
        return_type: ret_ty,
        is_async: *is_async,
        is_actor_method,
        is_inline: fn_is_inline,
        env_layout: None,
        body: fn_body,
    });
    functions.extend(extracted_closures);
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
            pace_hir::Stmt::Defer(block, _) => {
                collect_captures_and_mutations_in_block(block, captured, mutated);
            }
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
        pace_hir::Expr::Unsafe { block, .. } => {
            collect_captures_and_mutations_in_block(block, out, mutated);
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
        pace_hir::Expr::Tuple(elems, _) => {
            for e in elems {
                collect_captures_and_mutations_in_expr(e, out, mutated);
            }
        }
        pace_hir::Expr::IntLiteral(_, _)
        | pace_hir::Expr::FloatLiteral(_, _)
        | pace_hir::Expr::BoolLiteral(_, _)
        | pace_hir::Expr::StringLiteral(_, _)
        | pace_hir::Expr::BytesLiteral(_, _)
        | pace_hir::Expr::Null(_)
        | pace_hir::Expr::Ident(_, _, _, _) => {}
    }
}
