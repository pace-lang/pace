use super::{ImportSpec, ModuleScope, ResolvedField, ResolvedMethod, TypeLayout, VTableEntry};
use pace_hir::{Decl, HirId, Program};
use std::collections::HashMap;

use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::TypeChecker;

impl TypeChecker {
    pub(super) fn resolve_type_or_report(&mut self, ty: &pace_ast::Type) -> Result<Ty, String> {
        self.resolve_type(ty).map_err(|e| {
            let code = if e.starts_with("Unknown type:") {
                ErrorCode::UndefinedType
            } else {
                ErrorCode::TypeMismatch
            };
            self.report_err(e, ty.span(), code)
        })
    }

    pub fn check_program(&mut self, program: &Program) -> Result<(), String> {
        self.name_spans = program.name_spans.clone();
        self.collect_library_exports(program);
        // 0. Initialize module scopes
        for module_name in &program.module_order {
            let module = match program.modules.get(module_name) {
                Some(m) => m,
                None => return Err(format!("ICE: Module {} not found", module_name)),
            };
            let mut scope = ModuleScope::default();
            for decl in &module.declarations {
                if let Decl::Import {
                    path,
                    alias,
                    filter,
                    is_export,
                    span,
                } = decl
                    && !path.is_empty()
                {
                    let display_path = path
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(".");
                    let target_module = path
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join("_");
                    scope.import_decls.push((
                        display_path,
                        target_module.clone(),
                        *span,
                        *is_export,
                    ));
                    if let Some(a) = alias {
                        scope
                            .aliases
                            .insert(a.to_string(), (target_module.clone(), filter.clone()));
                        scope.alias_spans.insert(a.to_string(), *span);
                        if *is_export {
                            scope.wildcard_imports.push(ImportSpec {
                                target_module,
                                filter: filter.clone(),
                                is_export: true,
                                span: *span,
                            });
                        }
                    } else {
                        scope.wildcard_imports.push(ImportSpec {
                            target_module,
                            filter: filter.clone(),
                            is_export: *is_export,
                            span: *span,
                        });
                    }
                }
            }
            self.module_scopes.insert(module_name.to_string(), scope);
        }

        let mut declarations: Vec<(String, Decl)> = Vec::new();
        for module_name in &program.module_order {
            let module = match program.modules.get(module_name) {
                Some(m) => m,
                None => return Err(format!("ICE: Module {} not found", module_name)),
            };
            for decl in &module.declarations {
                declarations.push((module_name.to_string(), decl.clone()));
            }
        }

        let mut has_main = false;

        for (_, decl) in &declarations {
            if let Decl::Function { name, .. } = decl {
                if name == "main" {
                    has_main = true;
                }
            } else if let Decl::Expr(_, span) = decl {
                self.reporter.report(
                    Diagnostic::error("Top-level executable statements are not allowed")
                        .with_span(*span)
                        .with_hint("Wrap this code in a 'fn main()' block"),
                );
            }
        }

        // MVP: Assume it's an executable if it's not a library.
        // For now we will warn if main is missing instead of error, so we don't break old tests without main yet.
        if !has_main && !self.is_lib && !self.allow_missing_main {
            self.reporter.report(
                Diagnostic::warning("No 'main' function found")
                    .with_hint("Executables must have an entry point 'fn main()'"),
            );
        }

        // 1. Gather all top-level types (Structs/Classes/Actors/Enums/Traits)
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            match decl {
                Decl::Struct {
                    id,
                    name,
                    is_private,
                    generic_params,
                    annotations,
                    span,
                    ..
                } => {
                    let mut layout = TypeLayout::default();
                    for a in annotations {
                        match a.name.as_str() {
                            "repr" => {
                                if a.args.as_ref().is_some_and(|args| {
                                    args.len() == 1
                                        && args[0].label.is_none()
                                        && (matches!(
                                            &args[0].expr,
                                            pace_hir::Expr::Ident(_, sym, None, _) if sym.as_str() == "C"
                                        ) || matches!(
                                            &args[0].expr,
                                            pace_hir::Expr::StringLiteral(s, _) if s.trim_matches('"') == "C"
                                        ))
                                }) {
                                    layout.repr_c = true;
                                    self.repr_c_structs.insert(*id);
                                }
                            }
                            "packed" => {
                                layout.packed = true;
                            }
                            "align" => {
                                if let Some(args) = &a.args
                                    && args.len() == 1
                                    && args[0].label.is_none()
                                    && let pace_hir::Expr::IntLiteral(s, _) = &args[0].expr
                                    && let Ok(n) = s.parse::<u32>()
                                    && n > 0
                                    && n.is_power_of_two()
                                {
                                    layout.align = Some(n);
                                }
                            }
                            _ => {}
                        }
                    }
                    if layout.repr_c || layout.packed || layout.align.is_some() {
                        self.type_layouts.insert(*id, layout);
                    }
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.display_names
                        .insert(mangled_name.clone(), name.to_string());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    if generic_params.is_some() {
                        self.generic_templates
                            .insert(mangled_name.clone(), decl.clone());
                        self.generic_template_modules
                            .insert(mangled_name.clone(), module_name.to_string());
                        self.generic_templates_by_id
                            .insert(*id, mangled_name.clone());
                        if let Some(scope) = self.module_scopes.get_mut(module_name) {
                            scope.visible_symbols.insert(name.to_string(), mangled_name);
                        }
                        continue;
                    }
                    self.named_types.insert(mangled_name.clone(), (*id, 0));
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                Decl::Class {
                    id,
                    name,
                    is_private,
                    generic_params,
                    span,
                    ..
                } => {
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.display_names
                        .insert(mangled_name.clone(), name.to_string());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    if generic_params.is_some() {
                        self.generic_templates
                            .insert(mangled_name.clone(), decl.clone());
                        self.generic_template_modules
                            .insert(mangled_name.clone(), module_name.to_string());
                        self.generic_templates_by_id
                            .insert(*id, mangled_name.clone());
                        if let Some(scope) = self.module_scopes.get_mut(module_name) {
                            scope.visible_symbols.insert(name.to_string(), mangled_name);
                        }
                        continue;
                    }
                    self.named_types.insert(mangled_name.clone(), (*id, 1));
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                Decl::Actor {
                    id,
                    name,
                    is_private,
                    generic_params,
                    span,
                    ..
                } => {
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.display_names
                        .insert(mangled_name.clone(), name.to_string());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    if generic_params.is_some() {
                        self.generic_templates
                            .insert(mangled_name.clone(), decl.clone());
                        self.generic_template_modules
                            .insert(mangled_name.clone(), module_name.to_string());
                        self.generic_templates_by_id
                            .insert(*id, mangled_name.clone());
                        if let Some(scope) = self.module_scopes.get_mut(module_name) {
                            scope.visible_symbols.insert(name.to_string(), mangled_name);
                        }
                        continue;
                    }
                    self.named_types.insert(mangled_name.clone(), (*id, 3));
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                Decl::Trait {
                    id,
                    name,
                    is_private,
                    ..
                } => {
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.trait_id_to_name.insert(*id, mangled_name.clone());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    self.trait_defs.insert(mangled_name.clone(), decl.clone());
                    self.trait_defs.insert(name.to_string(), decl.clone());
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                Decl::Extension {
                    id,
                    name: Some(ext_name),
                    is_private,
                    span,
                    ..
                } => {
                    let mangled_name = format!("{}_{}", module_name, ext_name);
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(ext_name.to_string());
                    }
                    self.extension_names.insert(mangled_name.clone(), *id);
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope
                            .visible_symbols
                            .insert(ext_name.to_string(), mangled_name);
                    }
                }
                Decl::Extension { name: None, .. } => {}
                Decl::Enum {
                    id,
                    name,
                    is_private,
                    generic_params,
                    annotations,
                    span,
                    ..
                } => {
                    if annotations.iter().any(|a| {
                        a.name.as_str() == "repr"
                            && a.args.as_ref().is_some_and(|args| {
                                args.len() == 1
                                    && args[0].label.is_none()
                                    && (matches!(
                                        &args[0].expr,
                                        pace_hir::Expr::Ident(_, sym, None, _) if sym.as_str() == "C"
                                    ) || matches!(
                                        &args[0].expr,
                                        pace_hir::Expr::StringLiteral(s, _) if s.trim_matches('"') == "C"
                                    ))
                            })
                    }) {
                        self.type_layouts.insert(
                            *id,
                            TypeLayout {
                                repr_c: true,
                                packed: false,
                                align: None,
                            },
                        );
                    }
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.display_names
                        .insert(mangled_name.clone(), name.to_string());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    if generic_params.is_some() {
                        self.generic_templates
                            .insert(mangled_name.clone(), decl.clone());
                        self.generic_template_modules
                            .insert(mangled_name.clone(), module_name.to_string());
                        self.generic_templates_by_id
                            .insert(*id, mangled_name.clone());
                        if let Some(scope) = self.module_scopes.get_mut(module_name) {
                            scope.visible_symbols.insert(name.to_string(), mangled_name);
                        }
                        continue;
                    }
                    self.named_types.insert(mangled_name.clone(), (*id, 2));
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                Decl::TypeAlias {
                    id,
                    name,
                    generic_params,
                    ty,
                    is_private,
                    span,
                    ..
                } => {
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.display_names
                        .insert(mangled_name.clone(), name.to_string());
                    if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.private_symbols.insert(name.to_string());
                    }
                    self.type_aliases.insert(
                        mangled_name.clone(),
                        (generic_params.clone(), ty.clone(), module_name.to_string()),
                    );
                    self.resolved_global_names.insert(*id, mangled_name.clone());
                    self.global_spans.insert(mangled_name.clone(), *span);
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                }
                _ => {}
            }
        }

        // Resolve wildcard-imported types before Passes 1.5-3
        self.populate_wildcard_imports(program, false)?;

        // Defer body checking of any generics instantiated during signature/field passes (1.5-3.6)
        // until all module functions, vtables, and trait impls are registered.
        self.defer_generic_body_checks = true;

        // 1.5. Register static fields, const fields, methods, and enum variants
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            match decl {
                Decl::Struct {
                    name,
                    generic_params,
                    static_fields,
                    const_fields,
                    methods,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let mangled_name = format!("{}_{}", module_name, name);
                    for pace_hir::HirStaticFieldDef {
                        name: sf_name,
                        ty: sf_ty,
                        ..
                    } in static_fields
                    {
                        let resolved_ty = self.resolve_type(sf_ty).map_err(|e| {
                            self.reporter
                                .report(pace_errors::Diagnostic::error(e).with_span(sf_ty.span()));
                            "Type resolution failed".to_string()
                        })?;
                        self.static_fields_env
                            .insert(format!("{}_{}", mangled_name, sf_name), resolved_ty);
                    }
                    for pace_hir::HirConstFieldDef {
                        name: cf_name,
                        ty: cf_ty,
                        ..
                    } in const_fields
                    {
                        let resolved_ty = self.resolve_type(cf_ty).map_err(|e| {
                            self.reporter
                                .report(pace_errors::Diagnostic::error(e).with_span(cf_ty.span()));
                            "Type resolution failed".to_string()
                        })?;
                        self.const_env
                            .insert(format!("{}_{}", mangled_name, cf_name), resolved_ty);
                    }
                    for method in methods {
                        if let Decl::Function {
                            name: m_name,
                            generic_params: m_gps,
                            annotations,
                            params,
                            param_defaults,
                            return_type,
                            id: m_id,
                            span: m_span,
                            ..
                        } = method
                        {
                            let short_method_name = m_name.trim_prefix(&format!("{}_", name));
                            let method_mangled_name =
                                format!("{}_{}", mangled_name, short_method_name);
                            if m_gps.is_some() {
                                self.generic_templates
                                    .insert(method_mangled_name.clone(), method.clone());
                                self.generic_templates_by_id
                                    .insert(*m_id, method_mangled_name);
                                continue;
                            }
                            let mut param_tys = Vec::new();
                            let mut param_names = Vec::new();
                            for (_, p_name, pty) in params {
                                let p_ty = self.resolve_type(pty).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(pty.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?;
                                param_tys.push(p_ty);
                                param_names.push(p_name.to_string());
                            }
                            let ret_ty = if let Some(r) = return_type {
                                self.resolve_type(r).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(r.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?
                            } else {
                                Ty::Void
                            };
                            self.resolved_global_names
                                .insert(*m_id, method_mangled_name.clone());
                            self.fn_param_names
                                .insert(method_mangled_name.clone(), param_names);
                            self.fn_param_defaults
                                .insert(method_mangled_name.clone(), param_defaults.clone());
                            self.env.insert(
                                *m_id,
                                Ty::Function(param_tys.clone(), Box::new(ret_ty.clone())),
                            );
                            self.methods_env.insert(
                                method_mangled_name.clone(),
                                Ty::Function(param_tys, Box::new(ret_ty)),
                            );
                            if let Some(dep) = Self::extract_deprecation_info(annotations) {
                                self.deprecated_symbols
                                    .insert(method_mangled_name.clone(), dep);
                            }
                            self.global_spans.insert(method_mangled_name, *m_span);
                        }
                    }
                }
                Decl::Class {
                    name,
                    generic_params,
                    static_fields,
                    const_fields,
                    methods,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let mangled_name = format!("{}_{}", module_name, name);
                    for pace_hir::HirStaticFieldDef {
                        name: sf_name,
                        ty: sf_ty,
                        ..
                    } in static_fields
                    {
                        let resolved_ty = self.resolve_type(sf_ty).map_err(|e| {
                            self.reporter
                                .report(pace_errors::Diagnostic::error(e).with_span(sf_ty.span()));
                            "Type resolution failed".to_string()
                        })?;
                        self.static_fields_env
                            .insert(format!("{}_{}", mangled_name, sf_name), resolved_ty);
                    }
                    for pace_hir::HirConstFieldDef {
                        name: cf_name,
                        ty: cf_ty,
                        ..
                    } in const_fields
                    {
                        let resolved_ty = self.resolve_type(cf_ty).map_err(|e| {
                            self.reporter
                                .report(pace_errors::Diagnostic::error(e).with_span(cf_ty.span()));
                            "Type resolution failed".to_string()
                        })?;
                        self.const_env
                            .insert(format!("{}_{}", mangled_name, cf_name), resolved_ty);
                    }
                    for method in methods {
                        if let Decl::Function {
                            name: m_name,
                            generic_params: m_gps,
                            annotations,
                            params,
                            param_defaults,
                            return_type,
                            id: m_id,
                            span: m_span,
                            ..
                        } = method
                        {
                            let short_method_name = m_name.trim_prefix(&format!("{}_", name));
                            let method_mangled_name =
                                format!("{}_{}", mangled_name, short_method_name);
                            if m_gps.is_some() {
                                self.generic_templates
                                    .insert(method_mangled_name.clone(), method.clone());
                                self.generic_templates_by_id
                                    .insert(*m_id, method_mangled_name);
                                continue;
                            }
                            let mut param_tys = Vec::new();
                            let mut param_names = Vec::new();
                            for (_, p_name, pty) in params {
                                let p_ty = self.resolve_type(pty).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(pty.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?;
                                param_tys.push(p_ty);
                                param_names.push(p_name.to_string());
                            }
                            let ret_ty = if let Some(r) = return_type {
                                self.resolve_type(r).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(r.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?
                            } else {
                                Ty::Void
                            };
                            self.resolved_global_names
                                .insert(*m_id, method_mangled_name.clone());
                            self.fn_param_names
                                .insert(method_mangled_name.clone(), param_names);
                            self.fn_param_defaults
                                .insert(method_mangled_name.clone(), param_defaults.clone());
                            self.env.insert(
                                *m_id,
                                Ty::Function(param_tys.clone(), Box::new(ret_ty.clone())),
                            );
                            self.methods_env.insert(
                                method_mangled_name.clone(),
                                Ty::Function(param_tys, Box::new(ret_ty)),
                            );
                            if let Some(dep) = Self::extract_deprecation_info(annotations) {
                                self.deprecated_symbols
                                    .insert(method_mangled_name.clone(), dep);
                            }
                            self.global_spans.insert(method_mangled_name, *m_span);
                        }
                    }
                }
                Decl::Actor {
                    name,
                    generic_params,
                    methods,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let mangled_name = format!("{}_{}", module_name, name);
                    for method in methods {
                        if let Decl::Function {
                            name: m_name,
                            generic_params: m_gps,
                            annotations,
                            params,
                            param_defaults,
                            return_type,
                            id: m_id,
                            span: m_span,
                            ..
                        } = method
                        {
                            let short_method_name = m_name.trim_prefix(&format!("{}_", name));
                            let method_mangled_name =
                                format!("{}_{}", mangled_name, short_method_name);
                            if m_gps.is_some() {
                                self.generic_templates
                                    .insert(method_mangled_name.clone(), method.clone());
                                self.generic_templates_by_id
                                    .insert(*m_id, method_mangled_name);
                                continue;
                            }
                            let mut param_tys = Vec::new();
                            let mut param_names = Vec::new();
                            for (_, p_name, pty) in params {
                                let p_ty = self.resolve_type(pty).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(pty.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?;
                                param_tys.push(p_ty);
                                param_names.push(p_name.to_string());
                            }
                            let ret_ty = if let Some(r) = return_type {
                                self.resolve_type(r).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(r.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?
                            } else {
                                Ty::Void
                            };
                            self.resolved_global_names
                                .insert(*m_id, method_mangled_name.clone());
                            self.fn_param_names
                                .insert(method_mangled_name.clone(), param_names);
                            self.fn_param_defaults
                                .insert(method_mangled_name.clone(), param_defaults.clone());
                            self.env.insert(
                                *m_id,
                                Ty::Function(param_tys.clone(), Box::new(ret_ty.clone())),
                            );
                            self.methods_env.insert(
                                method_mangled_name.clone(),
                                Ty::Function(param_tys, Box::new(ret_ty)),
                            );
                            if let Some(dep) = Self::extract_deprecation_info(annotations) {
                                self.deprecated_symbols
                                    .insert(method_mangled_name.clone(), dep);
                            }
                            self.global_spans.insert(method_mangled_name, *m_span);
                        }
                    }
                }
                Decl::Extension {
                    id,
                    name,
                    generic_params,
                    target_type,
                    with,
                    methods,
                    is_private,
                    span,
                    ..
                } => {
                    let mangled_ext_name = name.map(|n| format!("{}_{}", module_name, n));
                    let ext_prefix = format!("__ext_{}_", id.0);
                    if let Some(gps) = generic_params {
                        let mut ext_methods = Vec::new();
                        for method in methods {
                            if let Decl::Function {
                                name: m_name,
                                is_static,
                                is_private: is_m_private,
                                span: m_span,
                                ..
                            } = method
                            {
                                let short_method_name = m_name.trim_prefix(&ext_prefix).to_string();
                                let template_key = format!("{}_{}", module_name, m_name);
                                let mut template_fn = method.clone();
                                if let Decl::Function {
                                    generic_params: ref mut fn_gps,
                                    ..
                                } = template_fn
                                {
                                    let mut combined = gps.clone();
                                    if let Some(existing) = fn_gps.take() {
                                        combined.extend(existing);
                                    }
                                    *fn_gps = Some(combined);
                                }
                                self.generic_templates
                                    .insert(template_key.clone(), template_fn);
                                ext_methods.push(crate::typechecker::ExtensionMethodInfo {
                                    short_name: short_method_name,
                                    mangled_fn_name: template_key,
                                    fn_ty: Ty::Void,
                                    is_static: *is_static,
                                    is_private: *is_m_private,
                                    span: *m_span,
                                });
                            }
                        }
                        self.extensions.push(crate::typechecker::ExtensionDef {
                            id: *id,
                            name: name.map(|n| n.to_string()),
                            mangled_name: mangled_ext_name,
                            module_name: module_name.to_string(),
                            is_private: *is_private,
                            generic_params: Some(gps.clone()),
                            target_type: target_type.clone(),
                            resolved_target_ty: None,
                            with_traits: with.iter().map(|w| w.to_string()).collect(),
                            methods: ext_methods,
                            decl: decl.clone(),
                            span: *span,
                        });
                        continue;
                    }
                    let resolved_target_ty = self.resolve_type_or_report(target_type)?;
                    let mut ext_methods = Vec::new();
                    for method in methods {
                        if let Decl::Function {
                            name: m_name,
                            params,
                            param_defaults,
                            return_type,
                            id: m_id,
                            span: m_span,
                            is_static,
                            is_private: is_m_private,
                            ..
                        } = method
                        {
                            let mut param_tys = Vec::new();
                            let mut param_names = Vec::new();
                            for (_, p_name, pty) in params {
                                let p_ty = self.resolve_type_or_report(pty)?;
                                param_tys.push(p_ty);
                                param_names.push(p_name.to_string());
                            }
                            let ret_ty = if let Some(r) = return_type {
                                self.resolve_type_or_report(r)?
                            } else {
                                Ty::Void
                            };
                            let short_method_name = m_name.trim_prefix(&ext_prefix).to_string();
                            let method_mangled_name = format!("{}_{}", module_name, m_name);
                            let fn_ty = Ty::Function(param_tys, Box::new(ret_ty));
                            self.resolved_global_names
                                .insert(*m_id, method_mangled_name.clone());
                            self.fn_param_names
                                .insert(method_mangled_name.clone(), param_names);
                            self.fn_param_defaults
                                .insert(method_mangled_name.clone(), param_defaults.clone());
                            self.env.insert(*m_id, fn_ty.clone());
                            self.methods_env
                                .insert(method_mangled_name.clone(), fn_ty.clone());
                            self.global_spans
                                .insert(method_mangled_name.clone(), *m_span);
                            ext_methods.push(crate::typechecker::ExtensionMethodInfo {
                                short_name: short_method_name,
                                mangled_fn_name: method_mangled_name,
                                fn_ty,
                                is_static: *is_static,
                                is_private: *is_m_private,
                                span: *m_span,
                            });
                        }
                    }
                    if !with.is_empty() {
                        let pkg_prefix = module_name.split('_').next().unwrap_or(module_name);
                        let target_hir_id = match &resolved_target_ty {
                            Ty::Struct(nid) | Ty::Class(nid) | Ty::Actor(nid) | Ty::Enum(nid) => {
                                Some(*nid)
                            }
                            _ => None,
                        };
                        let target_is_local = target_hir_id.is_some_and(|tid| {
                            self.named_types.iter().any(|(n, &(nid, _))| {
                                nid == tid
                                    && (n == module_name
                                        || n.starts_with(&format!("{}_", pkg_prefix)))
                            })
                        });
                        for w in with {
                            let trait_mangled = self
                                .module_scopes
                                .get(module_name)
                                .and_then(|s| s.visible_symbols.get(&w.to_string()))
                                .cloned()
                                .unwrap_or_else(|| format!("{}_{}", module_name, w));
                            let trait_is_local = trait_mangled == *module_name
                                || trait_mangled.starts_with(&format!("{}_", pkg_prefix));
                            if !target_is_local && !trait_is_local {
                                let msg = format!(
                                    "Cannot implement external trait '{}' for external type {} in extension (orphan rule: either the trait or target type must be defined in the current package)",
                                    w,
                                    self.display_ty(&resolved_target_ty)
                                );
                                self.reporter
                                    .report(Diagnostic::error(msg.clone()).with_span(*span));
                                return Err(msg);
                            }
                        }
                        if let Some(tid) = target_hir_id {
                            self.implemented_traits
                                .entry(tid)
                                .or_default()
                                .extend(with.iter().map(|w| w.to_string()));
                        }
                    }
                    self.extensions.push(crate::typechecker::ExtensionDef {
                        id: *id,
                        name: name.map(|n| n.to_string()),
                        mangled_name: mangled_ext_name,
                        module_name: module_name.to_string(),
                        is_private: *is_private,
                        generic_params: None,
                        target_type: target_type.clone(),
                        resolved_target_ty: Some(resolved_target_ty),
                        with_traits: with.iter().map(|w| w.to_string()).collect(),
                        methods: ext_methods,
                        decl: decl.clone(),
                        span: *span,
                    });
                }
                Decl::Enum {
                    id,
                    generic_params,
                    variants,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    for v in variants {
                        if let Some(fields) = &v.fields {
                            let mut param_tys = Vec::new();
                            for (_, fty) in fields {
                                let f_ty = self.resolve_type(fty).map_err(|e| {
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(e).with_span(fty.span()),
                                    );
                                    "Type resolution failed".to_string()
                                })?;
                                param_tys.push(f_ty);
                            }
                            self.env
                                .insert(v.id, Ty::Function(param_tys, Box::new(Ty::Enum(*id))));
                        } else {
                            self.env.insert(v.id, Ty::Enum(*id));
                        }
                    }
                }
                _ => {}
            }
        }

        // Pass 2: Register struct/class fields
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            match decl {
                Decl::Struct {
                    id,
                    generic_params,
                    fields,
                    with,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let mut resolved_fields = Vec::new();
                    for pace_hir::HirFieldDef {
                        name: fname,
                        ty: fty,
                        is_mut,
                        is_private,
                        ..
                    } in fields
                    {
                        resolved_fields.push(ResolvedField {
                            name: fname.to_string(),
                            ty: self.resolve_type_or_report(fty)?,
                            is_mut: *is_mut,
                            is_private: *is_private,
                        });
                    }
                    self.struct_defs.insert(*id, resolved_fields);
                    self.implemented_traits
                        .entry(*id)
                        .or_default()
                        .extend(with.iter().map(|w| w.to_string()));
                }
                Decl::Class {
                    id,
                    generic_params,
                    fields,
                    with,
                    ..
                }
                | Decl::Actor {
                    id,
                    generic_params,
                    fields,
                    with,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    let mut resolved_fields = Vec::new();
                    for pace_hir::HirFieldDef {
                        name: fname,
                        ty: fty,
                        is_mut,
                        is_private,
                        ..
                    } in fields
                    {
                        resolved_fields.push(ResolvedField {
                            name: fname.to_string(),
                            ty: self.resolve_type_or_report(fty)?,
                            is_mut: *is_mut,
                            is_private: *is_private,
                        });
                    }
                    self.class_defs.insert(*id, resolved_fields);
                    self.implemented_traits
                        .entry(*id)
                        .or_default()
                        .extend(with.iter().map(|w| w.to_string()));
                }
                Decl::Enum {
                    id,
                    generic_params,
                    variants,
                    ..
                } => {
                    if generic_params.is_some() {
                        continue;
                    }
                    self.enum_defs.insert(*id, variants.clone());
                }
                _ => {}
            }
        }

        // Pass 3: Register functions
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            if let Decl::Function {
                id: func_id,
                name,
                is_private,
                generic_params,
                annotations,
                params,
                param_defaults,
                return_type,
                is_extern,
                is_unsafe,
                span,
                ..
            } = decl
            {
                if *is_extern {
                    self.extern_fn_ids.insert(*func_id);
                    self.unsafe_fn_ids.insert(*func_id);
                    self.unsafe_fn_names.insert(name.to_string());
                }
                if *is_unsafe {
                    self.unsafe_fn_ids.insert(*func_id);
                    self.unsafe_fn_names.insert(name.to_string());
                    if module_name != "__main__" {
                        self.unsafe_fn_names
                            .insert(format!("{}::{}", module_name, name));
                    }
                }
                if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                    scope.private_symbols.insert(name.to_string());
                }
                if generic_params.is_some() {
                    let mangled_name = format!("{}_{}", module_name, name);
                    self.generic_templates
                        .insert(mangled_name.clone(), decl.clone());
                    self.generic_template_modules
                        .insert(mangled_name.clone(), module_name.to_string());
                    self.generic_templates_by_id
                        .insert(*func_id, mangled_name.clone());
                    if let Some(scope) = self.module_scopes.get_mut(module_name) {
                        scope.visible_symbols.insert(name.to_string(), mangled_name);
                    }
                    continue;
                }
                let mut param_tys = Vec::new();
                let mut param_names = Vec::new();
                for (_, p_name, pty) in params {
                    param_tys.push(self.resolve_type_or_report(pty)?);
                    param_names.push(p_name.to_string());
                }
                let ret_ty = if let Some(rty) = return_type {
                    self.resolve_type_or_report(rty)?
                } else {
                    Ty::Void
                };
                let mangled_name = if name == "main" {
                    name.to_string()
                } else {
                    format!("{}_{}", module_name, name)
                };
                self.fn_param_names
                    .insert(mangled_name.clone(), param_names);
                self.fn_param_defaults
                    .insert(mangled_name.clone(), param_defaults.clone());
                self.global_functions.insert(
                    mangled_name.clone(),
                    Ty::Function(param_tys, Box::new(ret_ty)),
                );
                if let Some(dep) = Self::extract_deprecation_info(annotations) {
                    self.deprecated_symbols.insert(mangled_name.clone(), dep);
                }
                self.global_spans.insert(mangled_name.clone(), *span);
                self.resolved_global_names
                    .insert(*func_id, mangled_name.clone());
                if *is_extern {
                    self.extern_fn_names.insert(mangled_name.clone());
                    self.unsafe_fn_names.insert(mangled_name.clone());
                }
                if *is_unsafe {
                    self.unsafe_fn_names.insert(mangled_name.clone());
                }

                if let Some(scope) = self.module_scopes.get_mut(module_name) {
                    scope.visible_symbols.insert(name.to_string(), mangled_name);
                }
            } else if let Decl::Let {
                id,
                name,
                is_private,
                span,
                ..
            }
            | Decl::Var {
                id,
                name,
                is_private,
                span,
                ..
            }
            | Decl::Const {
                id,
                name,
                is_private,
                span,
                ..
            }
            | Decl::ExternConst {
                id,
                name,
                is_private,
                span,
                ..
            } = decl
            {
                if *is_private && let Some(scope) = self.module_scopes.get_mut(module_name) {
                    scope.private_symbols.insert(name.to_string());
                }
                let mangled_name = format!("{}_{}", module_name, name);
                self.global_spans.insert(mangled_name.clone(), *span);
                self.resolved_global_names.insert(*id, mangled_name.clone());
                if let Some(scope) = self.module_scopes.get_mut(module_name) {
                    scope.visible_symbols.insert(name.to_string(), mangled_name);
                }
            }
        }

        // Resolve wildcard imports
        self.populate_wildcard_imports(program, true)?;

        // Pass 3.5: Construct V-Tables and Validate Overrides
        let mut class_methods: HashMap<HirId, Vec<ResolvedMethod>> = HashMap::new();
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            if let Decl::Class {
                id,
                name: decl_name,
                methods,
                ..
            } = decl
            {
                let mut cm = Vec::new();
                for m in methods {
                    if let Decl::Function {
                        name,
                        annotations,
                        is_private,
                        is_static,
                        span,
                        ..
                    } = m
                    {
                        let mangled_class_name = format!("{}_{}", module_name, decl_name);
                        let class_prefix = format!("{}_", decl_name);
                        let short_method_name = name.trim_prefix(&class_prefix);
                        let method_mangled_name =
                            format!("{}_{}", mangled_class_name, short_method_name);

                        if let Some(ty) = self.methods_env.get(&method_mangled_name) {
                            let base_name = short_method_name.to_string();
                            cm.push(ResolvedMethod {
                                name: base_name,
                                ty: ty.clone(),
                                mangled_name: method_mangled_name,
                                is_override: annotations
                                    .iter()
                                    .any(|a| a.name.as_str() == "override"),
                                is_static: *is_static,
                                is_private: *is_private,
                                span: *span,
                            });
                        }
                    }
                }
                class_methods.insert(*id, cm);
            }
        }

        let mut class_ids: Vec<HirId> = self.class_defs.keys().copied().collect();
        class_ids.sort_by_key(|id| id.0);
        for &id in &class_ids {
            let mut vtable: Vec<VTableEntry> = Vec::new();
            let mut hierarchy = Vec::new();
            let mut curr = Some(id);
            while let Some(c_id) = curr {
                hierarchy.push(c_id);
                curr = self.class_parents.get(&c_id).copied();
            }

            for &c_id in hierarchy.iter().rev() {
                if let Some(methods) = class_methods.get(&c_id) {
                    let mut seen_in_class = std::collections::HashSet::new();
                    for ResolvedMethod {
                        name: base_name,
                        ty,
                        mangled_name: full_name,
                        is_override,
                        is_static,
                        span,
                        ..
                    } in methods
                    {
                        if !seen_in_class.insert(base_name.as_str()) {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(format!(
                                    "Duplicate method '{}'",
                                    base_name
                                ))
                                .with_span(*span),
                            );
                            return Err(format!("Duplicate method '{}'", base_name));
                        }
                        if *is_static {
                            if *is_override {
                                self.reporter.report(
                                    pace_errors::Diagnostic::error(format!(
                                        "Static method '{}' cannot be marked as '@override'",
                                        base_name
                                    ))
                                    .with_span(*span),
                                );
                                return Err("Invalid static override".to_string());
                            }
                            continue;
                        }
                        if *is_override {
                            if let Some(pos) = vtable.iter().position(|v| &v.name == base_name) {
                                // Validate signature (ignoring the first `self` parameter's exact type, but checking length and other params)
                                let base_ty = &vtable[pos].ty;
                                let mut sig_match = false;
                                if let (
                                    Ty::Function(base_params, base_ret),
                                    Ty::Function(new_params, new_ret),
                                ) = (base_ty, ty)
                                    && *base_ret == *new_ret
                                    && base_params.len() == new_params.len()
                                {
                                    let mut params_match = true;
                                    for i in 1..base_params.len() {
                                        if base_params[i] != new_params[i] {
                                            params_match = false;
                                            break;
                                        }
                                    }
                                    if params_match {
                                        sig_match = true;
                                    }
                                }

                                if !sig_match {
                                    self.reporter.report(pace_errors::Diagnostic::error(format!("Method '{}' overrides parent method but has a different signature", base_name)).with_span(*span));
                                    return Err("Signature mismatch in override".to_string());
                                }
                                vtable[pos] = VTableEntry {
                                    name: base_name.to_string(),
                                    ty: ty.clone(),
                                    mangled_name: full_name.clone(),
                                };
                            } else {
                                self.reporter.report(pace_errors::Diagnostic::error(format!("Method '{}' marked as override but does not override any parent method", base_name)).with_span(*span));
                                return Err("Invalid override".to_string());
                            }
                        } else {
                            if vtable.iter().any(|v| &v.name == base_name) && base_name != "init" {
                                self.reporter.report(pace_errors::Diagnostic::error(format!("Method '{}' shadows a parent method. Use '@override' annotation", base_name)).with_span(*span));
                                return Err("Missing override keyword".to_string());
                            }
                            vtable.push(VTableEntry {
                                name: base_name.to_string(),
                                ty: ty.clone(),
                                mangled_name: full_name.clone(),
                            });
                        }
                    }
                }
            }
            self.class_vtables.insert(id, vtable);
        }

        // Pass 3.6: Validate trait implementation method signatures
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            if let Decl::Struct {
                id,
                name: decl_name,
                generic_params,
                with,
                span,
                ..
            }
            | Decl::Class {
                id,
                name: decl_name,
                generic_params,
                with,
                span,
                ..
            }
            | Decl::Actor {
                id,
                name: decl_name,
                generic_params,
                with,
                span,
                ..
            } = decl
            {
                for trait_ident in with {
                    self.mark_import_symbol_used(module_name, trait_ident.as_str());
                }
                if generic_params.is_some() {
                    continue;
                }
                let mangled_type_name = format!("{}_{}", module_name, decl_name);
                for trait_ident in with {
                    let trait_name = trait_ident.to_string();
                    let resolved_trait_name = self
                        .module_scopes
                        .get(module_name)
                        .and_then(|s| s.visible_symbols.get(&trait_name))
                        .cloned()
                        .unwrap_or_else(|| trait_name.clone());
                    if let Some(Decl::Trait {
                        id: trait_id,
                        methods: t_methods,
                        ..
                    }) = self
                        .trait_defs
                        .get(&resolved_trait_name)
                        .or_else(|| self.trait_defs.get(&trait_name))
                        .cloned()
                    {
                        self.type_trait_ids.entry(*id).or_default().push(trait_id);
                        for t_method in &t_methods {
                            if let Decl::Function {
                                name: t_m_name,
                                params: t_params,
                                return_type: t_ret,
                                body: t_body,
                                ..
                            } = t_method
                            {
                                let actual_name = t_m_name.trim_prefix(&format!("{}_", trait_name));
                                let impl_mangled = format!("{}_{}", mangled_type_name, actual_name);
                                let Some(Ty::Function(impl_params, impl_ret)) =
                                    self.methods_env.get(&impl_mangled).cloned()
                                else {
                                    if t_body.statements.is_empty() {
                                        let msg = format!(
                                            "Type '{}' must implement required method '{}' from trait '{}'",
                                            decl_name, actual_name, trait_name
                                        );
                                        self.reporter.report(
                                            pace_errors::Diagnostic::error(msg.clone())
                                                .with_span(*span),
                                        );
                                        return Err(msg);
                                    }
                                    continue;
                                };
                                let mut trait_param_tys = Vec::new();
                                for (_, _, pty) in t_params.iter().skip(1) {
                                    trait_param_tys.push(self.resolve_type_or_report(pty)?);
                                }
                                let trait_ret_ty = if let Some(rty) = t_ret {
                                    self.resolve_type_or_report(rty)?
                                } else {
                                    Ty::Void
                                };
                                let impl_non_self = if impl_params.is_empty() {
                                    &[][..]
                                } else {
                                    &impl_params[1..]
                                };
                                if impl_non_self != trait_param_tys.as_slice()
                                    || *impl_ret != trait_ret_ty
                                {
                                    let msg = format!(
                                        "Method '{}' on '{}' does not match signature in trait '{}'",
                                        actual_name, decl_name, trait_name
                                    );
                                    self.reporter.report(
                                        pace_errors::Diagnostic::error(msg.clone())
                                            .with_span(*span),
                                    );
                                    return Err(msg);
                                }
                            }
                        }
                    } else {
                        let msg = format!("Trait '{}' not found", trait_name);
                        self.reporter
                            .report(pace_errors::Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                }
            } else if let Decl::Extension { with, .. } = decl {
                for trait_ident in with {
                    self.mark_import_symbol_used(module_name, trait_ident.as_str());
                }
            }
        }

        // Populate trait_methods for all non-generic traits before checking decl bodies.
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            if let Decl::Trait {
                id: trait_id,
                name: trait_name,
                generic_params: None,
                methods: t_methods,
                ..
            } = decl
            {
                let mut sigs = Vec::new();
                for t_method in t_methods {
                    if let Decl::Function {
                        name: t_m_name,
                        params: t_params,
                        return_type: t_ret,
                        ..
                    } = t_method
                    {
                        let actual_name = t_m_name
                            .trim_prefix(&format!("{}_", trait_name))
                            .to_string();
                        let mut param_tys = vec![Ty::DynTrait(*trait_id)];
                        for (_, _, pty) in t_params.iter().skip(1) {
                            param_tys.push(self.resolve_type_or_report(pty)?);
                        }
                        let ret_ty = if let Some(rty) = t_ret {
                            self.resolve_type_or_report(rty)?
                        } else {
                            Ty::Void
                        };
                        sigs.push((actual_name, Ty::Function(param_tys, Box::new(ret_ty))));
                    }
                }
                self.trait_methods.insert(*trait_id, sigs);
            } else if let Decl::Extension { with, .. } = decl {
                for trait_ident in with {
                    self.mark_import_symbol_used(module_name, trait_ident.as_str());
                }
            }
        }

        self.defer_generic_body_checks = false;
        let mut first_decl_err: Option<String> = None;
        while !self.pending_generic_checks.is_empty() {
            let batch = std::mem::take(&mut self.pending_generic_checks);
            for (decl, def_mod) in batch {
                self.current_module = def_mod;
                if let Err(e) = self.check_decl(&decl)
                    && first_decl_err.is_none()
                {
                    first_decl_err = Some(e);
                }
            }
        }
        for (module_name, decl) in &declarations {
            self.current_module = Some(module_name.to_string());
            if let Err(e) = self.check_decl(decl)
                && first_decl_err.is_none()
            {
                first_decl_err = Some(e);
            }
        }

        // Pass 4: Unused Variables, Functions, and Imports Linter Sweep
        for (id, name, span) in &self.declared_bindings {
            let is_compiler_generated = self.is_compiler_generated_name(*id, name);
            if !self.used_bindings.contains(id)
                && !self.used_bindings_by_name.contains(name)
                && !self.exported_bindings.contains(id)
                && !name.starts_with('_')
                && name != "main"
                && name != "self"
                && !name.ends_with("_init")
                && !is_compiler_generated
            {
                self.reporter.report(
                    Diagnostic::warning(format!("unused variable or function: `{}`", name))
                        .with_span(*span)
                        .with_code(ErrorCode::UnusedVariable)
                        .with_hint(format!(
                            "if this is intentional, prefix it with an underscore: `_{}`",
                            name
                        ))
                        .with_fix(
                            format!("Prefix '{}' with '_'", name),
                            *span,
                            format!("_{}", name),
                        ),
                );
            }
        }

        let used_imports = self.used_import_spans.read().unwrap();
        let mut import_warnings = Vec::new();
        for (module_name, scope) in &self.module_scopes {
            if module_name == "std" || module_name.starts_with("std_") {
                continue;
            }
            for (target_display, target_module, span, is_export) in &scope.import_decls {
                if !*is_export
                    && *span != pace_span::Span::DUMMY
                    && self.module_scopes.contains_key(target_module)
                    && !used_imports.contains(&(module_name.clone(), *span))
                {
                    import_warnings.push((target_display.clone(), *span));
                }
            }
        }
        drop(used_imports);
        for (target_display, span) in import_warnings {
            self.reporter.report(
                Diagnostic::warning(format!("unused import: `{}`", target_display))
                    .with_span(span)
                    .with_code(ErrorCode::UnusedVariable)
                    .with_fix(
                        format!("Remove unused import '{}'", target_display),
                        span,
                        "",
                    ),
            );
        }

        match first_decl_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn collect_library_exports(&mut self, program: &Program) {
        if self.is_lib {
            let lib_entry_mod = if program.modules.contains_key(&pace_span::intern("lib")) {
                "lib"
            } else if let Some(last) = program.module_order.last() {
                last.as_str()
            } else {
                return;
            };
            if let Some(module) = program.modules.get(&pace_span::intern(lib_entry_mod)) {
                self.mark_module_exports(module);
            }
        } else {
            let entry_mod = program.module_order.last().map(|s| s.as_str());
            for (mod_name, module) in &program.modules {
                if Some(mod_name.as_str()) != entry_mod {
                    self.mark_module_exports(module);
                }
            }
        }
    }

    fn mark_module_exports(&mut self, module: &pace_hir::Module) {
        for decl in &module.declarations {
            match decl {
                Decl::Function { id, is_private, .. }
                | Decl::Let { id, is_private, .. }
                | Decl::Var { id, is_private, .. }
                | Decl::Const { id, is_private, .. }
                | Decl::ExternConst { id, is_private, .. }
                    if !*is_private =>
                {
                    self.exported_bindings.insert(*id);
                }
                Decl::Struct {
                    is_private,
                    methods,
                    ..
                }
                | Decl::Class {
                    is_private,
                    methods,
                    ..
                }
                | Decl::Actor {
                    is_private,
                    methods,
                    ..
                } if !*is_private => {
                    for method in methods {
                        if let Decl::Function {
                            id,
                            is_private: m_priv,
                            ..
                        } = method
                            && !*m_priv
                        {
                            self.exported_bindings.insert(*id);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn populate_wildcard_imports(
        &mut self,
        program: &Program,
        validate_missing: bool,
    ) -> Result<(), String> {
        for module_name in &program.module_order {
            if let Some(scope) = self.module_scopes.get_mut(&module_name.to_string()) {
                let own_exports: Vec<(String, String)> = scope
                    .visible_symbols
                    .iter()
                    .filter(|(k, _)| {
                        !scope.private_symbols.contains(*k) && !scope.imported_symbols.contains(*k)
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                for (k, v) in own_exports {
                    scope.exported_symbols.insert(k, v);
                }
            }
        }

        for module_name in &program.module_order {
            let imports = match self.module_scopes.get(&module_name.to_string()) {
                Some(s) => s.wildcard_imports.clone(),
                None => return Err(format!("ICE: Module scope {} not found", module_name)),
            };
            let mut to_visible = Vec::new();
            let mut to_export = Vec::new();

            for spec in &imports {
                let target_scope = match self.module_scopes.get(&spec.target_module) {
                    Some(s) => s,
                    None => continue,
                };
                let matched: Vec<(String, String, pace_span::Span)> = match &spec.filter {
                    None | Some(pace_hir::ImportFilter::Wildcard) => target_scope
                        .exported_symbols
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone(), spec.span))
                        .collect(),
                    Some(pace_hir::ImportFilter::Named(items)) => {
                        let mut out = Vec::new();
                        for item in items {
                            let ns = item.name.as_str();
                            let local_name = item.alias.map(|a| a.as_str()).unwrap_or(ns);
                            if let Some(mangled) = target_scope.exported_symbols.get(ns) {
                                out.push((local_name.to_string(), mangled.clone(), item.span));
                            } else if validate_missing {
                                let msg = if target_scope.private_symbols.contains(ns) {
                                    format!(
                                        "Symbol '{}' is private in module '{}'",
                                        ns, spec.target_module
                                    )
                                } else {
                                    format!(
                                        "Module '{}' does not export symbol '{}'",
                                        spec.target_module, ns
                                    )
                                };
                                self.reporter
                                    .report(Diagnostic::error(&msg).with_span(item.span));
                                return Err(msg);
                            }
                        }
                        out
                    }
                };
                for (sym, mangled, item_span) in matched {
                    to_visible.push((
                        sym.clone(),
                        mangled.clone(),
                        spec.is_export,
                        spec.span,
                        item_span,
                    ));
                    if spec.is_export {
                        to_export.push((sym, mangled));
                    }
                }
            }

            if let Some(scope) = self.module_scopes.get_mut(&module_name.to_string()) {
                for (name, mangled, is_export, spec_span, item_span) in to_visible {
                    let spans_entry = scope.symbol_import_spans.entry(name.clone()).or_default();
                    spans_entry.push(spec_span);
                    if item_span != spec_span {
                        spans_entry.push(item_span);
                    }
                    if !scope.visible_symbols.contains_key(&name) {
                        scope.visible_symbols.insert(name.clone(), mangled);
                        if !is_export {
                            scope.imported_symbols.insert(name);
                        }
                    }
                }
                for (name, mangled) in to_export {
                    scope
                        .exported_symbols
                        .entry(name.clone())
                        .or_insert(mangled);
                    if self.is_lib {
                        self.used_bindings_by_name.insert(name);
                    }
                }
            }
        }
        Ok(())
    }
}
