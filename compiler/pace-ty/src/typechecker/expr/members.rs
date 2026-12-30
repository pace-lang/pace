use super::super::ResolvedField;
use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};
use pace_hir::Expr;

use super::super::TypeChecker;

impl TypeChecker {
    pub(super) fn check_index_on_ty(
        &mut self,
        target_ty: Ty,
        index: &Expr,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let prev_exp = self.current_expected_ty.take();
        let index_ty = match &target_ty {
            Ty::List(_) | Ty::Bytes | Ty::Array(_, _) => {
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
                        .with_span(index.span())
                        .with_code(ErrorCode::TypeMismatch),
                    );
                }
                Ok(*elem)
            }
            Ty::Array(elem, _) => {
                if index_ty != Ty::Int {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Array index must be int, got {}",
                            self.display_ty(&index_ty)
                        ))
                        .with_span(index.span())
                        .with_code(ErrorCode::TypeMismatch),
                    );
                }
                Ok(*elem)
            }
            Ty::Bytes => {
                if index_ty != Ty::Int {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Bytes index must be int, got {}",
                            self.display_ty(&index_ty)
                        ))
                        .with_span(index.span())
                        .with_code(ErrorCode::TypeMismatch),
                    );
                }
                Ok(Ty::Int)
            }
            Ty::Map(k, v) => {
                if index_ty != *k {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "Map key must be {}, got {}",
                            self.display_ty(&k),
                            self.display_ty(&index_ty)
                        ))
                        .with_span(index.span())
                        .with_code(ErrorCode::TypeMismatch),
                    );
                }
                Ok(Self::wrap_optional(&v))
            }
            other => {
                let msg = format!("Cannot index into type '{}'", self.display_ty(&other));
                Err(self.report_err(msg, span, ErrorCode::TypeMismatch))
            }
        }
    }

    pub(crate) fn check_member_on_ty(
        &mut self,
        obj_ty: Ty,
        member: &pace_span::Symbol,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let recv_display = self.display_ty(&obj_ty);
        let diag_len = self.reporter.diagnostics.len();
        let res = match self.check_member_on_ty_inner(obj_ty.clone(), member, span) {
            Ok(ty) => Ok(ty),
            Err(inherent_err) => match self.resolve_extension_member(&obj_ty, member, span) {
                Ok(Some(ext_ty)) => {
                    self.reporter.diagnostics.truncate(diag_len);
                    Ok(ext_ty)
                }
                Ok(None) => Err(inherent_err),
                Err(ambig_err) => {
                    self.reporter.diagnostics.truncate(diag_len);
                    Err(ambig_err)
                }
            },
        };
        if let Ok(ref ty) = res {
            let hover = if let Some(method_name) = self.resolved_member_methods.get(&span).cloned()
            {
                self.format_fn_signature(&format!("{}.{}", recv_display, member), &method_name, ty)
            } else if matches!(ty, Ty::Function(_, _) | Ty::Closure(_, _)) {
                self.format_fn_signature(&format!("{}.{}", recv_display, member), "", ty)
            } else {
                format!(
                    "(field) {}.{}: {}",
                    recv_display,
                    member,
                    self.display_ty(ty)
                )
            };
            self.hover_info.insert(span, hover);
        }
        res
    }

    pub fn is_extension_visible_in_current_module(
        &self,
        ext: &crate::typechecker::ExtensionDef,
    ) -> bool {
        let Some(cur_mod) = &self.current_module else {
            return true;
        };
        if &ext.module_name == cur_mod {
            return true;
        }
        if ext.is_private {
            return false;
        }
        let Some(scope) = self.module_scopes.get(cur_mod) else {
            return false;
        };
        if let Some(mangled) = &ext.mangled_name
            && scope.visible_symbols.values().any(|v| v == mangled)
        {
            return true;
        }
        if ext.with_traits.iter().any(|t| {
            let trait_mangled = format!("{}_{}", ext.module_name, t);
            scope.visible_symbols.values().any(|v| v == &trait_mangled)
        }) {
            return true;
        }
        let filter_matches = |filter: &Option<pace_hir::ImportFilter>| match filter {
            None | Some(pace_hir::ImportFilter::Wildcard) => true,
            Some(pace_hir::ImportFilter::Named(items)) => items.iter().any(|item| {
                let n = item.name.as_str();
                ext.name.as_deref() == Some(n) || ext.with_traits.iter().any(|t| t == n)
            }),
        };
        if scope
            .wildcard_imports
            .iter()
            .any(|w| w.target_module == ext.module_name && filter_matches(&w.filter))
        {
            return true;
        }
        scope
            .aliases
            .values()
            .any(|(target_mod, filter)| target_mod == &ext.module_name && filter_matches(filter))
    }

    pub(super) fn resolve_extension_member(
        &mut self,
        obj_ty: &Ty,
        member: &pace_span::Symbol,
        span: pace_span::Span,
    ) -> Result<Option<Ty>, String> {
        self.resolve_extension_member_filtered(obj_ty, member, span, None)
    }

    pub(super) fn resolve_extension_member_for_id(
        &mut self,
        ext_id: pace_hir::HirId,
        obj_ty: &Ty,
        member: &pace_span::Symbol,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        match self.resolve_extension_member_filtered(obj_ty, member, span, Some(ext_id))? {
            Some(ty) => Ok(ty),
            None => Err(format!(
                "Extension has no method '{}' for type {}",
                member,
                self.display_ty(obj_ty)
            )),
        }
    }

    pub(super) fn resolve_extension_static_member(
        &mut self,
        ext_id: pace_hir::HirId,
        member: &pace_span::Symbol,
        span: pace_span::Span,
    ) -> Result<Ty, String> {
        let member_str = member.as_str();
        let cur_mod = self.current_module.clone();
        for ext in &self.extensions {
            if ext.id != ext_id {
                continue;
            }
            for m in &ext.methods {
                if !m.is_static || m.short_name != member_str {
                    continue;
                }
                if m.is_private && cur_mod.as_deref() != Some(ext.module_name.as_str()) {
                    return Err(format!("Static method '{}' is private", member_str));
                }
                self.resolved_member_methods
                    .insert(span, m.mangled_fn_name.clone());
                self.used_bindings_by_name.insert(m.mangled_fn_name.clone());
                self.definition_info.insert(span, m.span);
                if let (Some(cur), Some(ext_name)) = (&cur_mod, &ext.name) {
                    self.mark_import_symbol_used(cur, ext_name);
                }
                return Ok(m.fn_ty.clone());
            }
        }
        Err(format!("Extension has no static method '{}'", member_str))
    }

    fn resolve_extension_member_filtered(
        &mut self,
        obj_ty: &Ty,
        member: &pace_span::Symbol,
        span: pace_span::Span,
        only_ext_id: Option<pace_hir::HirId>,
    ) -> Result<Option<Ty>, String> {
        let member_str = member.as_str();
        let cur_mod = self.current_module.clone();
        let mut matches: Vec<(String, Ty, pace_span::Span, Option<String>)> = Vec::new();
        let mut pending_generics: Vec<(
            String,
            pace_ast::Type,
            pace_hir::GenericParams,
            pace_span::Span,
            Option<String>,
        )> = Vec::new();

        for ext in &self.extensions {
            if let Some(req_id) = only_ext_id
                && ext.id != req_id
            {
                continue;
            }
            if only_ext_id.is_none() && !self.is_extension_visible_in_current_module(ext) {
                continue;
            }
            if let Some(ref target_ty) = ext.resolved_target_ty {
                if target_ty != obj_ty {
                    continue;
                }
                for m in &ext.methods {
                    if m.is_static || m.short_name != member_str {
                        continue;
                    }
                    if m.is_private && cur_mod.as_deref() != Some(ext.module_name.as_str()) {
                        continue;
                    }
                    matches.push((
                        m.mangled_fn_name.clone(),
                        m.fn_ty.clone(),
                        m.span,
                        ext.name.clone(),
                    ));
                }
            } else if let Some(ref gps) = ext.generic_params {
                for m in &ext.methods {
                    if m.is_static || m.short_name != member_str {
                        continue;
                    }
                    if m.is_private && cur_mod.as_deref() != Some(ext.module_name.as_str()) {
                        continue;
                    }
                    pending_generics.push((
                        m.mangled_fn_name.clone(),
                        ext.target_type.clone(),
                        gps.clone(),
                        m.span,
                        ext.name.clone(),
                    ));
                }
            }
        }

        for (template_key, target_type, gps, m_span, ext_name) in pending_generics {
            let mut inferred = std::collections::HashMap::new();
            super::calls::infer_generic_args_from_param(
                &target_type,
                obj_ty,
                &gps,
                &self.named_types,
                &mut inferred,
            );
            if inferred.len() == gps.len() {
                let mut ast_args = Vec::with_capacity(gps.len());
                for (param_name, _, _) in &gps {
                    if let Some(ty) = inferred.get(&param_name.to_string())
                        && let Some(ast_ty) =
                            super::calls::ty_to_ast_type(ty, &self.named_types, span)
                    {
                        ast_args.push(ast_ty);
                    }
                }
                if ast_args.len() == gps.len()
                    && let Ok((func_ty, mono_name)) =
                        self.instantiate_generic_named(&template_key, &ast_args)
                {
                    matches.push((mono_name, func_ty, m_span, ext_name));
                }
            }
        }

        match matches.len() {
            0 => Ok(None),
            1 => {
                let Some((mangled_fn_name, fn_ty, def_span, ext_name)) = matches.into_iter().next()
                else {
                    return Err("ICE: expected single matched extension method".to_string());
                };
                self.resolved_member_methods
                    .insert(span, mangled_fn_name.clone());
                self.used_bindings_by_name.insert(mangled_fn_name);
                self.definition_info.insert(span, def_span);
                if let (Some(cur), Some(ename)) = (&cur_mod, &ext_name) {
                    self.mark_import_symbol_used(cur, ename);
                }
                Ok(Some(fn_ty))
            }
            _ => {
                let ext_labels: Vec<String> = matches
                    .iter()
                    .map(|(_, _, _, name)| {
                        name.clone()
                            .unwrap_or_else(|| "<unnamed extension>".to_string())
                    })
                    .collect();
                Err(format!(
                    "Ambiguous extension method '{}' on type {} (defined in: {})",
                    member_str,
                    self.display_ty(obj_ty),
                    ext_labels.join(", ")
                ))
            }
        }
    }

    fn check_member_on_ty_inner(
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
                if let Some(mty) = self.methods_env.get(&method_name).cloned() {
                    self.resolved_member_methods
                        .insert(span, method_name.clone());
                    self.used_bindings_by_name.insert(method_name.clone());
                    let short_struct = struct_name.split('_').next_back().unwrap_or(struct_name);
                    self.used_bindings_by_name
                        .insert(format!("{}_{}", short_struct, member));
                    if let Some(def_span) = self.global_spans.get(&method_name) {
                        self.definition_info.insert(span, *def_span);
                    }
                    self.emit_deprecation_warning(member, &method_name, span);
                    return Ok(mty);
                }

                let msg = format!("Struct has no member '{}'", member);
                if let Some(hint) =
                    self.suggest_similar_member_hint(member.as_str(), struct_name, fields, None)
                {
                    return Err(self.report_err_with_hint(
                        msg,
                        span,
                        ErrorCode::UnknownField,
                        hint,
                    ));
                }
                Err(self.report_err(msg, span, ErrorCode::UnknownField))
            }
            Ty::DynTrait(trait_id) => {
                if let Some(methods) = self.trait_methods.get(&trait_id)
                    && let Some((slot_idx, (_, mty))) = methods
                        .iter()
                        .enumerate()
                        .find(|(_, (mname, _))| mname == member)
                {
                    self.resolved_dyn_methods.insert(span, (trait_id, slot_idx));
                    return Ok(mty.clone());
                }
                let tname = self
                    .trait_id_to_name
                    .get(&trait_id)
                    .map(|s| s.as_str())
                    .unwrap_or("Trait");
                let msg = format!("Trait '{}' has no method '{}'", tname, member);
                if let Some(hint) =
                    self.suggest_similar_trait_method_hint(member.as_str(), trait_id)
                {
                    return Err(self.report_err_with_hint(
                        msg,
                        span,
                        ErrorCode::UnknownField,
                        hint,
                    ));
                }
                Err(self.report_err(msg, span, ErrorCode::UnknownField))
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
                    if let Some(mty) = self.methods_env.get(&method_name).cloned() {
                        self.resolved_member_methods
                            .insert(span, method_name.clone());
                        self.used_bindings_by_name.insert(method_name.clone());
                        let short_class = cname.split('_').next_back().unwrap_or(cname);
                        self.used_bindings_by_name
                            .insert(format!("{}_{}", short_class, member));
                        if let Some(def_span) = self.global_spans.get(&method_name) {
                            self.definition_info.insert(span, *def_span);
                        }
                        self.emit_deprecation_warning(member, &method_name, span);
                        return Ok(mty);
                    }
                    curr_class_id = self.class_parents.get(&cid).copied();
                }

                let msg = format!("Class/Actor has no member '{}'", member);
                if let Some(hint) = self.suggest_similar_member_hint(
                    member.as_str(),
                    class_name,
                    fields,
                    Some(hir_id),
                ) {
                    return Err(self.report_err_with_hint(
                        msg,
                        span,
                        ErrorCode::UnknownField,
                        hint,
                    ));
                }
                Err(self.report_err(msg, span, ErrorCode::UnknownField))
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
            Ty::Array(_, _) => match member.as_str() {
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                _ => Err(format!("Array has no member '{}'", member)),
            },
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
                "reverse" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                "sort" => {
                    if matches!(elem.as_ref(), Ty::Int | Ty::Float | Ty::String)
                        || matches!(elem.as_ref(), Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float))
                    {
                        Ok(Ty::Function(vec![], Box::new(Ty::Void)))
                    } else {
                        Err(format!(
                            "List.sort() requires int, float, or string elements, found List<{}> (use sortBy instead)",
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
                "sortBy" => Ok(Ty::Function(
                    vec![Ty::Closure(
                        vec![*elem.clone(), *elem.clone()],
                        Box::new(Ty::Int),
                    )],
                    Box::new(Ty::Void),
                )),
                "remove" => {
                    self.validate_list_comparable_elem(elem.as_ref(), "remove")?;
                    Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Bool)))
                }
                "removeWhere" => Ok(Ty::Function(
                    vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                    Box::new(Ty::Void),
                )),
                "toSet" => {
                    if matches!(elem.as_ref(), Ty::Int | Ty::Float | Ty::String | Ty::Bool) {
                        Ok(Ty::Function(vec![], Box::new(Ty::Set(elem.clone()))))
                    } else {
                        Err(format!(
                            "List.toSet() requires hashable elements (int, float, string, bool), found List<{}>",
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
                "enumerate" => Ok(Ty::Function(
                    vec![Ty::Closure(
                        vec![Ty::Int, *elem.clone()],
                        Box::new(Ty::Void),
                    )],
                    Box::new(Ty::Void),
                )),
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
                "clone" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                "concat" => Ok(Ty::Function(
                    vec![Ty::List(elem.clone())],
                    Box::new(Ty::List(elem.clone())),
                )),
                "take" | "skip" => Ok(Ty::Function(
                    vec![Ty::Int],
                    Box::new(Ty::List(elem.clone())),
                )),
                "chunk" => Ok(Ty::Function(
                    vec![Ty::Int],
                    Box::new(Ty::List(Box::new(Ty::List(elem.clone())))),
                )),
                "sorted" => {
                    if matches!(elem.as_ref(), Ty::Int | Ty::Float | Ty::String)
                        || matches!(elem.as_ref(), Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float))
                    {
                        Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone()))))
                    } else {
                        Err(format!(
                            "List.sorted() requires int, float, string, int?, or float? elements, found List<{}>",
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
                "lastIndexOf" => {
                    self.validate_list_comparable_elem(elem.as_ref(), "lastIndexOf")?;
                    Ok(Ty::Function(vec![*elem.clone()], Box::new(Ty::Int)))
                }
                "sum" => {
                    if matches!(elem.as_ref(), Ty::Int | Ty::Float) {
                        Ok(Ty::Function(vec![], elem.clone()))
                    } else {
                        Err(format!(
                            "List.sum() requires List<int> or List<float>, found List<{}>",
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
                "min" | "max" => {
                    if matches!(elem.as_ref(), Ty::Int | Ty::Float | Ty::String) {
                        Ok(Ty::Function(
                            vec![],
                            Box::new(Self::wrap_optional(elem.as_ref())),
                        ))
                    } else {
                        Err(format!(
                            "List.{}() requires int, float, or string elements, found List<{}>",
                            member,
                            self.display_ty(elem.as_ref())
                        ))
                    }
                }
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
                "getOrPut" => Ok(Ty::Function(
                    vec![*k.clone(), Ty::Closure(vec![], v.clone())],
                    v.clone(),
                )),
                "has" | "containsKey" => Ok(Ty::Function(vec![*k.clone()], Box::new(Ty::Bool))),
                "remove" => Ok(Ty::Function(
                    vec![*k.clone()],
                    Box::new(Self::wrap_optional(v.as_ref())),
                )),
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                "keys" => Ok(Ty::Function(vec![], Box::new(Ty::List(k.clone())))),
                "values" => Ok(Ty::Function(vec![], Box::new(Ty::List(v.clone())))),
                "entries" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::List(Box::new(Ty::List(Box::new(Ty::Any))))),
                )),
                "clone" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::Map(k.clone(), v.clone())),
                )),
                "merge" => Ok(Ty::Function(
                    vec![Ty::Map(k.clone(), v.clone())],
                    Box::new(Ty::Map(k.clone(), v.clone())),
                )),
                "forEach" => Ok(Ty::Function(
                    vec![Ty::Closure(
                        vec![*k.clone(), *v.clone()],
                        Box::new(Ty::Void),
                    )],
                    Box::new(Ty::Void),
                )),
                "filter" => Ok(Ty::Function(
                    vec![Ty::Closure(
                        vec![*k.clone(), *v.clone()],
                        Box::new(Ty::Bool),
                    )],
                    Box::new(Ty::Map(k.clone(), v.clone())),
                )),
                "any" | "every" => Ok(Ty::Function(
                    vec![Ty::Closure(
                        vec![*k.clone(), *v.clone()],
                        Box::new(Ty::Bool),
                    )],
                    Box::new(Ty::Bool),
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
                    "clone" => Ok(Ty::Function(vec![], Box::new(set_ty.clone()))),
                    "toList" => Ok(Ty::Function(vec![], Box::new(Ty::List(elem.clone())))),
                    "forEach" => Ok(Ty::Function(
                        vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Void))],
                        Box::new(Ty::Void),
                    )),
                    "filter" => Ok(Ty::Function(
                        vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                        Box::new(set_ty.clone()),
                    )),
                    "any" | "every" => Ok(Ty::Function(
                        vec![Ty::Closure(vec![*elem.clone()], Box::new(Ty::Bool))],
                        Box::new(Ty::Bool),
                    )),
                    "union" | "intersection" | "difference" | "symmetricDifference" => {
                        Ok(Ty::Function(vec![set_ty.clone()], Box::new(set_ty)))
                    }
                    "isSubsetOf" | "isSupersetOf" | "isDisjointWith" => {
                        Ok(Ty::Function(vec![set_ty], Box::new(Ty::Bool)))
                    }
                    _ => Err(format!("Set has no member '{}'", member)),
                }
            }
            Ty::String => match member.as_str() {
                "len" | "byteLen" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "contains" | "startsWith" | "endsWith" => {
                    Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Bool)))
                }
                "startsWithAt" => Ok(Ty::Function(vec![Ty::String, Ty::Int], Box::new(Ty::Bool))),
                "indexOf" | "lastIndexOf" => Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Int))),
                "indexOfFrom" => Ok(Ty::Function(vec![Ty::String, Ty::Int], Box::new(Ty::Int))),
                "trim" | "trimStart" | "trimEnd" | "toLower" | "toUpper" => {
                    Ok(Ty::Function(vec![], Box::new(Ty::String)))
                }
                "asCStr" => Ok(Ty::Function(vec![], Box::new(Ty::CStr))),
                "repeat" => Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::String))),
                "padStart" | "padEnd" => Ok(Ty::Function(
                    vec![Ty::Int, Ty::String],
                    Box::new(Ty::String),
                )),
                "byteAt" => Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::Int))),
                "bytes" => Ok(Ty::Function(vec![], Box::new(Ty::List(Box::new(Ty::Int))))),
                "lines" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::List(Box::new(Ty::String))),
                )),
                "slice" | "sliceBytes" => {
                    Ok(Ty::Function(vec![Ty::Int, Ty::Int], Box::new(Ty::String)))
                }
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
                "__iter" => Ok(Ty::Function(
                    vec![],
                    Box::new(Ty::List(Box::new(Ty::String))),
                )),
                "toString" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                _ => Err(format!("string has no member '{}'", member)),
            },
            ref t if t.is_numeric() => match member.as_str() {
                "toInt" => Ok(Ty::Function(vec![], Box::new(Ty::Int))),
                "toFloat" | "toF64" => Ok(Ty::Function(vec![], Box::new(Ty::Float))),
                "toF32" => Ok(Ty::Function(vec![], Box::new(Ty::Float32))),
                "toI8" => Ok(Ty::Function(vec![], Box::new(Ty::Int8))),
                "toI16" => Ok(Ty::Function(vec![], Box::new(Ty::Int16))),
                "toI32" => Ok(Ty::Function(vec![], Box::new(Ty::Int32))),
                "toI64" => Ok(Ty::Function(vec![], Box::new(Ty::Int64))),
                "toU8" => Ok(Ty::Function(vec![], Box::new(Ty::UInt8))),
                "toU16" => Ok(Ty::Function(vec![], Box::new(Ty::UInt16))),
                "toU32" => Ok(Ty::Function(vec![], Box::new(Ty::UInt32))),
                "toU64" => Ok(Ty::Function(vec![], Box::new(Ty::UInt64))),
                "abs" if matches!(t, Ty::Int | Ty::Float) => {
                    Ok(Ty::Function(vec![], Box::new(t.clone())))
                }
                "toString" if matches!(t, Ty::Int | Ty::Float) => {
                    Ok(Ty::Function(vec![], Box::new(Ty::String)))
                }
                _ => Err(format!("{} has no member '{}'", self.display_ty(t), member)),
            },
            Ty::Bool => match member.as_str() {
                "toInt" => Ok(Ty::Function(vec![], Box::new(Ty::Int))),
                "toString" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                _ => Err(format!("bool has no member '{}'", member)),
            },
            Ty::Weak(inner) => match member.as_str() {
                "upgrade" => Ok(Ty::Function(vec![], Box::new(Ty::Optional(inner.clone())))),
                _ => Err(format!(
                    "Weak<{}> has no member '{}'",
                    self.display_ty(inner.as_ref()),
                    member
                )),
            },
            Ty::StringBuilder => match member.as_str() {
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "append" | "appendLine" => Ok(Ty::Function(vec![Ty::String], Box::new(Ty::Void))),
                "appendInt" | "appendByte" => Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::Void))),
                "appendFloat" => Ok(Ty::Function(vec![Ty::Float], Box::new(Ty::Void))),
                "appendBool" => Ok(Ty::Function(vec![Ty::Bool], Box::new(Ty::Void))),
                "toString" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                _ => Err(format!("StringBuilder has no member '{}'", member)),
            },
            Ty::Bytes => match member.as_str() {
                "len" => Ok(Ty::Int),
                "isEmpty" | "isNotEmpty" => Ok(Ty::Bool),
                "get" => Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::Int))),
                "set" => Ok(Ty::Function(vec![Ty::Int, Ty::Int], Box::new(Ty::Void))),
                "push" => Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::Void))),
                "append" => Ok(Ty::Function(vec![Ty::Bytes], Box::new(Ty::Void))),
                "concat" => Ok(Ty::Function(vec![Ty::Bytes], Box::new(Ty::Bytes))),
                "slice" => Ok(Ty::Function(vec![Ty::Int, Ty::Int], Box::new(Ty::Bytes))),
                "toString" => Ok(Ty::Function(vec![], Box::new(Ty::String))),
                "toList" => Ok(Ty::Function(vec![], Box::new(Ty::List(Box::new(Ty::Int))))),
                "asPtr" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Bytes.asPtr()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::Ptr(Box::new(Ty::UInt8)))))
                }
                "clear" => Ok(Ty::Function(vec![], Box::new(Ty::Void))),
                _ => Err(format!("Bytes has no member '{}'", member)),
            },
            Ty::CStr => match member.as_str() {
                "isNull" => Ok(Ty::Function(vec![], Box::new(Ty::Bool))),
                "byteLen" => {
                    self.require_unsafe(
                        "Raw C string operation 'CStr.byteLen()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::Int)))
                }
                "toString" => {
                    self.require_unsafe(
                        "Raw C string operation 'CStr.toString()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::String)))
                }
                "asPtr" => {
                    self.require_unsafe(
                        "Raw pointer operation 'CStr.asPtr()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::Ptr(Box::new(Ty::Void)))))
                }
                _ => Err(format!("CStr has no member '{}'", member)),
            },

            Ty::Ptr(inner) => match member.as_str() {
                "isNull" => Ok(Ty::Function(vec![], Box::new(Ty::Bool))),
                "read" => {
                    if *inner == Ty::Void {
                        let msg = "Cannot dereference 'Ptr<Unit>' (void*); cast to a concrete pointer type first (e.g. Ptr<int>.cast(ptr))".to_string();
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(span)
                                .with_hint("Use Ptr<T>.cast(ptr) before calling .read()"),
                        );
                        return Err(msg);
                    }
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.read()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], inner))
                }
                "write" => {
                    if *inner == Ty::Void {
                        let msg = "Cannot write through 'Ptr<Unit>' (void*); cast to a concrete pointer type first (e.g. Ptr<int>.cast(ptr))".to_string();
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(span)
                                .with_hint("Use Ptr<T>.cast(ptr) before calling .write()"),
                        );
                        return Err(msg);
                    }
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.write()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![*inner], Box::new(Ty::Void)))
                }
                "offset" => {
                    if *inner == Ty::Void {
                        let msg = "Cannot perform pointer arithmetic on 'Ptr<Unit>' (void*); cast to a concrete pointer type first (e.g. Ptr<uint8>.cast(ptr))".to_string();
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(span)
                                .with_hint("Use Ptr<T>.cast(ptr) before calling .offset()"),
                        );
                        return Err(msg);
                    }
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.offset()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![Ty::Int], Box::new(Ty::Ptr(inner))))
                }
                "free" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.free()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::Void)))
                }
                "readPtr" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.readPtr()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(vec![], Box::new(Ty::Ptr(Box::new(Ty::Void)))))
                }
                "writePtr" => {
                    self.require_unsafe(
                        "Raw pointer operation 'Ptr.writePtr()' requires an 'unsafe' block or 'unsafe fn'".to_string(),
                        span,
                    )?;
                    Ok(Ty::Function(
                        vec![Ty::Ptr(Box::new(Ty::Void))],
                        Box::new(Ty::Void),
                    ))
                }
                _ => Err(format!("Ptr has no member '{}'", member)),
            },
            Ty::Result(ok_ty, _) => match member.as_str() {
                "isOk" | "isError" => Ok(Ty::Function(vec![], Box::new(Ty::Bool))),
                "toOptional" => Ok(Ty::Function(
                    vec![],
                    Box::new(Self::wrap_optional(ok_ty.as_ref())),
                )),
                "unwrapOr" => Ok(Ty::Function(vec![*ok_ty.clone()], ok_ty.clone())),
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
