use super::ResolvedField;
use pace_hir::{Decl, Expr, HirId, Stmt};

use crate::ty::Ty;
use pace_errors::{Diagnostic, ErrorCode};

use super::TypeChecker;

impl TypeChecker {
    /// Returns true for compiler-synthesized methods (on named types) and
    /// monomorphized generic declarations so lint passes do not warn on them.
    pub(super) fn is_compiler_generated_name(&self, id: HirId, name: &str) -> bool {
        let type_prefix = name.rsplit_once('_').map(|(prefix, _)| prefix);
        self.named_types.keys().any(|k| {
            name.starts_with(k)
                || type_prefix.is_some_and(|tp| k == tp || k.ends_with(&format!("_{}", tp)))
                || k.split('_')
                    .next_back()
                    .is_some_and(|short_k| name.starts_with(&format!("{}_", short_k)))
        }) || self.display_names.contains_key(name)
            || self
                .resolved_global_names
                .get(&id)
                .is_some_and(|m| self.display_names.contains_key(m))
    }

    fn validate_link_annotations(&mut self, decl: &Decl) -> Result<(), String> {
        for annot in decl.annotations() {
            if annot.name.as_str() != "link" {
                continue;
            }
            let Some(args) = &annot.args else {
                let msg =
                    "@link requires at least one library name string (e.g., @link(\"sqlite3\"))"
                        .to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            };
            if args.is_empty() {
                let msg =
                    "@link requires at least one library name string (e.g., @link(\"sqlite3\"))"
                        .to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            for arg in args {
                if let Some(lbl) = &arg.label
                    && lbl.as_str() != "framework"
                {
                    let msg = format!(
                        "@link does not support label '{}'; use positional library names or 'framework: \"Name\"'",
                        lbl.as_str()
                    );
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                    return Err(msg);
                }
                match &arg.expr {
                    Expr::StringLiteral(s, _) if !s.trim_matches('"').trim().is_empty() => {}
                    _ => {
                        let msg = "@link arguments must be non-empty string literals".to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(arg.expr.span()));
                        return Err(msg);
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_header_annotations(&mut self, decl: &Decl) -> Result<(), String> {
        for annot in decl.annotations() {
            if annot.name.as_str() != "header" {
                continue;
            }
            let is_extern_decl = matches!(
                decl,
                Decl::Function {
                    is_extern: true,
                    ..
                } | Decl::ExternConst { .. }
            );
            if !is_extern_decl {
                let msg =
                    "@header(...) is only supported on 'extern fn' or 'extern const' declarations"
                        .to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            let Some(args) = &annot.args else {
                let msg = "@header requires at least one header path string (e.g., @header(\"sqlite3.h\"))".to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            };
            if args.is_empty() {
                let msg = "@header requires at least one header path string (e.g., @header(\"sqlite3.h\"))".to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            for arg in args {
                if arg.label.is_some() {
                    let msg = "@header arguments cannot be labeled".to_string();
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                    return Err(msg);
                }
                match &arg.expr {
                    Expr::StringLiteral(s, _) if !s.trim_matches('"').trim().is_empty() => {}
                    _ => {
                        let msg = "@header arguments must be non-empty string literals".to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(arg.expr.span()));
                        return Err(msg);
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_cname_annotations(&mut self, decl: &Decl) -> Result<(), String> {
        for annot in decl.annotations() {
            if annot.name.as_str() != "cname" {
                continue;
            }
            let is_extern_decl = matches!(
                decl,
                Decl::Function {
                    is_extern: true,
                    ..
                } | Decl::ExternConst { .. }
            );
            if !is_extern_decl {
                let msg =
                    "@cname(...) is only supported on 'extern fn' or 'extern const' declarations"
                        .to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            let Some(args) = &annot.args else {
                let msg = "@cname requires a C symbol name string (e.g., @cname(\"sqlite3_open\"))"
                    .to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            };
            if args.len() != 1 {
                let msg = "@cname requires exactly one C symbol name string".to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            let arg = &args[0];
            if arg.label.is_some() {
                let msg = "@cname argument cannot be labeled".to_string();
                self.reporter
                    .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                return Err(msg);
            }
            match &arg.expr {
                Expr::StringLiteral(s, _) if !s.trim_matches('"').trim().is_empty() => {}
                _ => {
                    let msg = "@cname argument must be a non-empty string literal".to_string();
                    self.reporter
                        .report(Diagnostic::error(msg.clone()).with_span(arg.expr.span()));
                    return Err(msg);
                }
            }
        }
        Ok(())
    }

    fn validate_repr_annotations(&mut self, decl: &Decl) -> Result<(), String> {
        for annot in decl.annotations() {
            match annot.name.as_str() {
                "repr" => match decl {
                    Decl::Struct { id, name, span, .. } => {
                        let Some(args) = &annot.args else {
                            let msg = "@repr requires an argument (e.g., @repr(C))".to_string();
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                            return Err(msg);
                        };
                        if args.len() != 1 || args[0].label.is_some() {
                            let msg = "@repr expects a single unlabeled argument (e.g., @repr(C))"
                                .to_string();
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                            return Err(msg);
                        }
                        let is_c = match &args[0].expr {
                            Expr::Ident(_, sym, None, _) => sym.as_str() == "C",
                            Expr::StringLiteral(s, _) => s.trim_matches('"') == "C",
                            _ => false,
                        };
                        if !is_c {
                            let msg =
                                "Unsupported @repr layout (only @repr(C) is supported)".to_string();
                            self.reporter.report(
                                Diagnostic::error(msg.clone()).with_span(args[0].expr.span()),
                            );
                            return Err(msg);
                        }
                        let fields = self.struct_defs.get(id).cloned().unwrap_or_default();
                        if fields.is_empty() {
                            let msg =
                                format!("@repr(C) struct '{}' must have at least one field", name);
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(*span));
                            return Err(msg);
                        }
                        let mut visiting = std::collections::HashSet::new();
                        visiting.insert(*id);
                        for f in fields {
                            self.validate_ffi_type(&f.ty, false, true, *span, &mut visiting)?;
                        }
                    }
                    Decl::Enum {
                        name,
                        variants,
                        span,
                        ..
                    } => {
                        let Some(args) = &annot.args else {
                            let msg = "@repr requires an argument (e.g., @repr(C))".to_string();
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                            return Err(msg);
                        };
                        if args.len() != 1 || args[0].label.is_some() {
                            let msg = "@repr expects a single unlabeled argument (e.g., @repr(C))"
                                .to_string();
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                            return Err(msg);
                        }
                        let is_c = match &args[0].expr {
                            Expr::Ident(_, sym, None, _) => sym.as_str() == "C",
                            Expr::StringLiteral(s, _) => s.trim_matches('"') == "C",
                            _ => false,
                        };
                        if !is_c {
                            let msg =
                                "Unsupported @repr layout (only @repr(C) is supported)".to_string();
                            self.reporter.report(
                                Diagnostic::error(msg.clone()).with_span(args[0].expr.span()),
                            );
                            return Err(msg);
                        }
                        if variants.is_empty() {
                            let msg =
                                format!("@repr(C) enum '{}' must have at least one variant", name);
                            self.reporter
                                .report(Diagnostic::error(msg.clone()).with_span(*span));
                            return Err(msg);
                        }
                        let mut visiting = std::collections::HashSet::new();
                        for v in variants {
                            if let Some(fields) = &v.fields {
                                for (_, fty) in fields {
                                    let resolved = self.resolve_type(fty)?;
                                    self.validate_ffi_type(
                                        &resolved,
                                        false,
                                        true,
                                        *span,
                                        &mut visiting,
                                    )?;
                                }
                            }
                        }
                    }
                    _ => {
                        let msg = "@repr(...) is only supported on struct and enum declarations"
                            .to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    }
                },
                "packed" => {
                    let Decl::Struct { id, name, span, .. } = decl else {
                        let msg = "@packed is only supported on struct declarations".to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    };
                    if annot.args.as_ref().is_some_and(|a| !a.is_empty()) {
                        let msg = "@packed does not take arguments".to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    }
                    let fields = self.struct_defs.get(id).cloned().unwrap_or_default();
                    if fields.is_empty() {
                        let msg = format!("@packed struct '{}' must have at least one field", name);
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(*span));
                        return Err(msg);
                    }
                    let mut visiting = std::collections::HashSet::new();
                    visiting.insert(*id);
                    for f in fields {
                        self.validate_ffi_type(&f.ty, false, true, *span, &mut visiting)?;
                    }
                }
                "align" => {
                    if !matches!(decl, Decl::Struct { .. }) {
                        let msg = "@align(N) is only supported on struct declarations".to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    }
                    let Some(args) = &annot.args else {
                        let msg =
                            "@align requires a power-of-two integer argument (e.g., @align(16))"
                                .to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    };
                    if args.len() != 1 || args[0].label.is_some() {
                        let msg =
                            "@align expects a single unlabeled integer argument (e.g., @align(16))"
                                .to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(annot.span));
                        return Err(msg);
                    }
                    let valid = match &args[0].expr {
                        Expr::IntLiteral(s, _) => s
                            .parse::<u32>()
                            .ok()
                            .is_some_and(|n| n > 0 && n.is_power_of_two()),
                        _ => false,
                    };
                    if !valid {
                        let msg = "@align argument must be a positive power-of-two integer (e.g., 1, 2, 4, 8, 16, 32, 64)"
                            .to_string();
                        self.reporter
                            .report(Diagnostic::error(msg.clone()).with_span(args[0].expr.span()));
                        return Err(msg);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn validate_ffi_type(
        &mut self,
        ty: &Ty,
        is_return: bool,
        in_struct: bool,
        span: pace_span::Span,
        visiting: &mut std::collections::HashSet<HirId>,
    ) -> Result<(), String> {
        match ty {
            t if t.is_numeric() || matches!(t, Ty::Bool | Ty::CStr | Ty::Ptr(_)) => Ok(()),
            Ty::Array(elem, _) if in_struct => {
                self.validate_ffi_type(elem, false, true, span, visiting)
            }
            Ty::String if !in_struct => Ok(()),
            Ty::String => {
                let msg = "Type 'string' is not FFI-safe inside a struct used by extern fn (use Ptr or pass string directly as an extern fn parameter)".to_string();
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::InvalidArguments),
                );
                Err(msg)
            }
            Ty::Void if is_return && !in_struct => Ok(()),
            Ty::Closure(params, ret) | Ty::Function(params, ret) if !in_struct => {
                for p in params {
                    self.validate_ffi_type(p, false, false, span, visiting)?;
                }
                if matches!(ret.as_ref(), Ty::String) {
                    let msg = "Type 'string' cannot be returned from an FFI callback because the Pace string may be freed after the callback returns".to_string();
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::InvalidArguments)
                            .with_hint("Return 'CStr' or 'Ptr<uint8>' with explicit lifetime/ownership instead"),
                    );
                    return Err(msg);
                }
                self.validate_ffi_type(ret, true, false, span, visiting)?;
                Ok(())
            }
            Ty::Struct(id) => {
                if !self.repr_c_structs.contains(id) {
                    let struct_name = self
                        .resolved_global_names
                        .get(id)
                        .and_then(|m| self.display_names.get(m))
                        .cloned()
                        .unwrap_or_else(|| "struct".to_string());
                    let msg = format!(
                        "Struct '{}' must be annotated with '@repr(C)' to be used in an FFI signature or nested inside a '@repr(C)' struct",
                        struct_name
                    );
                    self.reporter.report(
                        Diagnostic::error(msg.clone())
                            .with_span(span)
                            .with_code(ErrorCode::InvalidArguments)
                            .with_hint(format!("Add '@repr(C)' above 'struct {}'", struct_name)),
                    );
                    return Err(msg);
                }
                if !visiting.insert(*id) {
                    return Ok(());
                }
                let fields = self.struct_defs.get(id).cloned().unwrap_or_default();
                for f in fields {
                    self.validate_ffi_type(&f.ty, false, true, span, visiting)?;
                }
                visiting.remove(id);
                Ok(())
            }
            other => {
                let kind = if in_struct {
                    "struct field"
                } else if is_return {
                    "return"
                } else {
                    "parameter"
                };
                let msg = format!(
                    "Type '{}' is not FFI-safe as an extern fn {} type (allowed: int, float, bool, {}Ptr, FFI-safe struct{})",
                    self.display_ty(other),
                    kind,
                    if in_struct { "" } else { "string, " },
                    if is_return && !in_struct {
                        ", Unit"
                    } else {
                        ""
                    }
                );
                self.reporter.report(
                    Diagnostic::error(msg.clone())
                        .with_span(span)
                        .with_code(ErrorCode::InvalidArguments),
                );
                Err(msg)
            }
        }
    }

    pub fn check_decl(&mut self, decl: &Decl) -> Result<(), String> {
        self.validate_link_annotations(decl)?;
        self.validate_header_annotations(decl)?;
        self.validate_cname_annotations(decl)?;
        self.validate_repr_annotations(decl)?;
        match decl {
            &pace_hir::Decl::Import { .. } => Ok(()),
            Decl::Let {
                id,
                name,
                ty: explicit_ty,
                value,
                is_private: _,
                span,
            } => {
                let mut expected_ty = None;
                if let Some(explicit) = explicit_ty {
                    expected_ty = Some(self.resolve_type(explicit)?);
                }

                let mut ty = if let Some(val) = value {
                    self.initialized_bindings.insert(*id);
                    let prev_expected = self.current_expected_ty.take();
                    self.current_expected_ty = expected_ty.clone();
                    let res = self.check_expr(val);
                    self.current_expected_ty = prev_expected;
                    res?
                } else {
                    let expected = match expected_ty.clone() {
                        Some(ty) => ty,
                        None => {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(
                                    "Variable declaration must have a type or an initializer",
                                )
                                .with_span(*span)
                                .with_code(pace_errors::ErrorCode::TypeMismatch),
                            );
                            return Err("Variable declaration must have a type or an initializer"
                                .to_string());
                        }
                    };
                    if let Ty::Optional(_) = expected {
                        self.initialized_bindings.insert(*id);
                    }
                    expected
                };

                if let Some(expected) = expected_ty
                    && ty != expected
                {
                    if expected != Ty::Optional(Box::new(ty.clone())) {
                        self.reporter.report(
                            pace_errors::Diagnostic::error(format!(
                                "Type mismatch: expected {}, got {}",
                                self.display_ty(&expected),
                                self.display_ty(&ty)
                            ))
                            .with_span(explicit_ty.as_ref().map(|t| t.span()).unwrap_or(*span)),
                        );
                        return Err("Type mismatch".to_string());
                    }
                    ty = expected;
                }
                self.env.insert(*id, ty.clone());
                self.local_types.insert(*id, ty.clone());
                if let Some(mangled_name) = self.resolved_global_names.get(id).cloned() {
                    self.global_vars.insert(mangled_name, ty.clone());
                }
                self.mutability_env.insert(*id, false); // Let is immutable
                let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                self.declared_bindings
                    .push((*id, name.to_string(), name_span));
                Ok(())
            }
            Decl::Var {
                id,
                name,
                ty: explicit_ty,
                value,
                is_private: _,
                span,
            } => {
                let mut ty = if let Some(val) = value {
                    self.initialized_bindings.insert(*id);
                    self.check_expr(val)?
                } else {
                    let explicit = match explicit_ty.as_ref() {
                        Some(t) => t,
                        None => {
                            self.reporter.report(
                                pace_errors::Diagnostic::error("Class field must have a type")
                                    .with_span(*span)
                                    .with_code(pace_errors::ErrorCode::TypeMismatch),
                            );
                            return Err("Class field must have a type".to_string());
                        }
                    };
                    let expected = self.resolve_type(explicit)?;
                    if let Ty::Optional(_) = expected {
                        self.initialized_bindings.insert(*id);
                    }
                    expected
                };

                if let Some(explicit) = explicit_ty {
                    let expected = self.resolve_type(explicit)?;
                    if ty != expected {
                        if expected != Ty::Optional(Box::new(ty.clone())) {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(format!(
                                    "Type mismatch: expected {}, got {}",
                                    self.display_ty(&expected),
                                    self.display_ty(&ty)
                                ))
                                .with_span(explicit.span()),
                            );
                            return Err("Type mismatch".to_string());
                        }
                        ty = expected;
                    }
                }
                self.env.insert(*id, ty.clone());
                self.local_types.insert(*id, ty.clone());
                if let Some(mangled_name) = self.resolved_global_names.get(id).cloned() {
                    self.global_vars.insert(mangled_name, ty.clone());
                }
                self.mutability_env.insert(*id, true); // Var is mutable
                let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                self.declared_bindings
                    .push((*id, name.to_string(), name_span));
                Ok(())
            }
            Decl::Const {
                id,
                name,
                ty: explicit_ty,
                value,
                is_private: _,
                span,
            } => {
                let mut ty = self.check_expr(value)?;
                if let Some(explicit) = explicit_ty {
                    let expected = self.resolve_type(explicit)?;
                    if ty != expected {
                        if expected != Ty::Optional(Box::new(ty.clone())) {
                            self.reporter.report(
                                pace_errors::Diagnostic::error(format!(
                                    "Type mismatch: expected {}, got {}",
                                    self.display_ty(&expected),
                                    self.display_ty(&ty)
                                ))
                                .with_span(explicit.span()),
                            );
                            return Err("Type mismatch".to_string());
                        }
                        ty = expected;
                    }
                }
                self.env.insert(*id, ty.clone());
                self.local_types.insert(*id, ty.clone());
                if let Some(mangled_name) = self.resolved_global_names.get(id).cloned() {
                    self.global_vars.insert(mangled_name, ty);
                }
                self.initialized_bindings.insert(*id);
                self.mutability_env.insert(*id, false);
                let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                self.declared_bindings
                    .push((*id, name.to_string(), name_span));
                Ok(())
            }
            Decl::ExternConst {
                id,
                name,
                ty: ast_ty,
                is_private: _,
                annotations: _,
                span,
            } => {
                let ty = self.resolve_type(ast_ty)?;
                let mut visiting = std::collections::HashSet::new();
                self.validate_ffi_type(&ty, true, false, *span, &mut visiting)?;
                self.env.insert(*id, ty.clone());
                self.local_types.insert(*id, ty.clone());
                if let Some(mangled_name) = self.resolved_global_names.get(id).cloned() {
                    self.global_vars.insert(mangled_name, ty);
                }
                self.initialized_bindings.insert(*id);
                self.mutability_env.insert(*id, false);
                let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                self.declared_bindings
                    .push((*id, name.to_string(), name_span));
                Ok(())
            }
            Decl::Struct {
                id,
                generic_params,
                methods,
                static_fields,
                const_fields,
                ..
            } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                self.env.insert(*id, Ty::Struct(*id));
                for pace_hir::HirStaticFieldDef {
                    ty: sf_ty,
                    value: sf_expr,
                    ..
                } in static_fields
                {
                    let expected_ty = self.resolve_type(sf_ty)?;
                    let expr_ty = self.check_expr(sf_expr)?;
                    if expected_ty != expr_ty {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Type mismatch: expected {}, got {}",
                                self.display_ty(&expected_ty),
                                self.display_ty(&expr_ty)
                            ))
                            .with_span(sf_expr.span())
                            .with_code(ErrorCode::TypeMismatch),
                        );
                        return Err("Type mismatch".to_string());
                    }
                }
                for pace_hir::HirConstFieldDef {
                    ty: cf_ty,
                    value: cf_expr,
                    ..
                } in const_fields
                {
                    let expected_ty = self.resolve_type(cf_ty)?;
                    let expr_ty = self.check_expr(cf_expr)?;
                    if expected_ty != expr_ty {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Type mismatch: expected {}, got {}",
                                self.display_ty(&expected_ty),
                                self.display_ty(&expr_ty)
                            ))
                            .with_span(cf_expr.span())
                            .with_code(ErrorCode::TypeMismatch),
                        );
                        return Err("Type mismatch".to_string());
                    }
                }
                self.check_methods(methods)
            }
            Decl::Class {
                id,
                generic_params,
                methods,
                static_fields,
                const_fields,
                ..
            } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                self.env.insert(*id, Ty::Class(*id));
                for pace_hir::HirStaticFieldDef {
                    ty: sf_ty,
                    value: sf_expr,
                    ..
                } in static_fields
                {
                    let expected_ty = self.resolve_type(sf_ty)?;
                    let expr_ty = self.check_expr(sf_expr)?;
                    if expected_ty != expr_ty {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Type mismatch: expected {}, got {}",
                                self.display_ty(&expected_ty),
                                self.display_ty(&expr_ty)
                            ))
                            .with_span(sf_expr.span())
                            .with_code(ErrorCode::TypeMismatch),
                        );
                        return Err("Type mismatch".to_string());
                    }
                }
                for pace_hir::HirConstFieldDef {
                    ty: cf_ty,
                    value: cf_expr,
                    ..
                } in const_fields
                {
                    let expected_ty = self.resolve_type(cf_ty)?;
                    let expr_ty = self.check_expr(cf_expr)?;
                    if expected_ty != expr_ty {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Type mismatch: expected {}, got {}",
                                self.display_ty(&expected_ty),
                                self.display_ty(&expr_ty)
                            ))
                            .with_span(cf_expr.span())
                            .with_code(ErrorCode::TypeMismatch),
                        );
                        return Err("Type mismatch".to_string());
                    }
                }
                self.check_methods(methods)
            }
            Decl::Enum {
                id, generic_params, ..
            } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                self.env.insert(*id, Ty::Enum(*id));
                Ok(())
            }
            Decl::Expr(expr, _) => {
                self.check_expr(expr)?;
                Ok(())
            }
            Decl::Function {
                id,
                name,
                generic_params,
                params,
                param_defaults,
                return_type,
                body,
                span,
                is_static,
                is_async,
                is_extern,
                is_unsafe,
                ..
            } => {
                if *is_extern {
                    if generic_params.is_some() {
                        let msg =
                            format!("extern fn '{}' cannot have generic type parameters", name);
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(*span)
                                .with_code(ErrorCode::InvalidArguments),
                        );
                        return Err(msg);
                    }
                    if *is_async {
                        let msg = format!("extern fn '{}' cannot be async", name);
                        self.reporter.report(
                            Diagnostic::error(msg.clone())
                                .with_span(*span)
                                .with_code(ErrorCode::InvalidArguments),
                        );
                        return Err(msg);
                    }
                    let mut visiting = std::collections::HashSet::new();
                    for (_, _, pty) in params {
                        let ty = self.resolve_type(pty)?;
                        self.validate_ffi_type(&ty, false, false, *span, &mut visiting)?;
                    }
                    let ret_ty = if let Some(rty) = &return_type {
                        self.resolve_type(rty)?
                    } else {
                        Ty::Void
                    };
                    self.validate_ffi_type(&ret_ty, true, false, *span, &mut visiting)?;
                    let name_span = self.name_spans.get(id).copied().unwrap_or(*span);
                    self.declared_bindings
                        .push((*id, name.to_string(), name_span));
                    self.initialized_bindings.insert(*id);
                    return Ok(());
                }
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    for (_, _, pty) in params {
                        self.mark_ast_type_imports_used(pty);
                    }
                    if let Some(rty) = return_type {
                        self.mark_ast_type_imports_used(rty);
                    }
                    self.generic_templates
                        .insert(name.to_string(), decl.clone());
                    self.generic_templates_by_id.insert(*id, name.to_string());
                    return Ok(());
                }

                let mangled_name = if let Some(m) = self.resolved_global_names.get(id) {
                    m.clone()
                } else {
                    format!(
                        "{}_{}",
                        self.current_module.as_ref().unwrap_or(&"".to_string()),
                        name
                    )
                };

                let is_compiler_generated = self.is_compiler_generated_name(*id, name);

                if !is_compiler_generated {
                    let name_span = self.name_spans.get(id).copied().unwrap_or_else(|| {
                        let offset = if *is_static {
                            10
                        } else if *is_async {
                            9
                        } else {
                            3
                        };
                        pace_span::Span::new(
                            span.file_id,
                            span.start + offset as u32,
                            span.start + (offset + name.len()) as u32,
                        )
                    });

                    if name.trim_start_matches('_').contains('_')
                        && name != "main"
                        && !name.ends_with("_init")
                        && !name.as_str().starts_with("__ext_")
                    {
                        let leading: String = name.chars().take_while(|&c| c == '_').collect();
                        let rest = &name[leading.len()..];
                        let mut camel = leading;
                        for (idx, part) in rest.split('_').filter(|p| !p.is_empty()).enumerate() {
                            if idx == 0 {
                                camel.push_str(part);
                            } else {
                                let mut chars = part.chars();
                                if let Some(first) = chars.next() {
                                    camel.extend(first.to_uppercase());
                                    camel.push_str(chars.as_str());
                                }
                            }
                        }
                        self.reporter.report(
                            Diagnostic::warning(format!(
                                "Function '{}' should use camelCase, not snake_case",
                                name
                            ))
                            .with_span(name_span)
                            .with_code(ErrorCode::SnakeCaseName)
                            .with_hint(format!("Rename to '{}'", camel))
                            .with_fix(
                                format!("Rename '{}' to '{}'", name, camel),
                                name_span,
                                camel,
                            ),
                        );
                    }

                    self.declared_bindings
                        .push((*id, name.to_string(), name_span));
                }
                self.initialized_bindings.insert(*id);

                // Definite assignment check for initializers
                if name.ends_with("_init") {
                    let type_name = name.trim_end_matches("_init");
                    let mut assigned_fields = std::collections::HashSet::new();
                    let self_id = params
                        .iter()
                        .find(|(_, name, _)| name == "self")
                        .map(|(id, _, _)| *id);

                    // Simple analysis: collect all `self.field = value` assignments in the top-level block
                    for stmt in &body.statements {
                        if let Stmt::ExprStmt(Expr::Assign { target, .. }, _) = stmt
                            && let Expr::MemberAccess { object, member, .. } = &**target
                            && let Expr::Ident(obj_id, _, _, _) = &**object
                            && Some(*obj_id) == self_id
                        {
                            assigned_fields.insert(member.to_string());
                        }
                    }

                    let mangled_type_name = mangled_name.trim_end_matches("_init");
                    if let Some(&(hir_id, kind)) = self
                        .named_types
                        .get(mangled_type_name)
                        .or_else(|| self.named_types.get(type_name))
                    {
                        let fields = if kind == 1 {
                            self.class_defs.get(&hir_id)
                        } else if kind == 0 {
                            self.struct_defs.get(&hir_id)
                        } else {
                            None
                        };

                        if let Some(fields) = fields {
                            for ResolvedField { name: fname, .. } in fields {
                                if !assigned_fields.contains(fname) {
                                    self.reporter.report(Diagnostic::error(format!("Field '{}' must be initialized", fname))
                                        .with_span(*span)
                                        .with_hint(format!("Assign a value to 'self.{}' in the init method, or initialize it inline", fname)));
                                    return Err("Definite assignment error".to_string());
                                }
                            }
                        }
                    }
                }

                for (i, (_, param_name, pty)) in params.iter().enumerate() {
                    if let Some(Some(def_expr)) = param_defaults.get(i) {
                        let expected_ty = self.resolve_type(pty)?;
                        let prev_expected = self.current_expected_ty.take();
                        self.current_expected_ty = Some(expected_ty.clone());
                        let def_ty_res = self.check_expr(def_expr);
                        self.current_expected_ty = prev_expected;
                        let def_ty = def_ty_res?;
                        if !self.is_assignable(&expected_ty, &def_ty) {
                            let msg = format!(
                                "Default value for parameter '{}' expects type {}, got {}",
                                param_name,
                                self.display_ty(&expected_ty),
                                self.display_ty(&def_ty)
                            );
                            self.reporter.report(
                                Diagnostic::error(msg.clone())
                                    .with_span(def_expr.span())
                                    .with_code(ErrorCode::TypeMismatch),
                            );
                            return Err(msg);
                        }
                    }
                }

                let outer_env = self.push_env_scope();
                let prev_fn = self.current_fn_name.take();
                self.current_fn_name = Some(mangled_name.clone());
                for (param_id, param_name, pty) in params {
                    let ty = self.resolve_type(pty)?;
                    let is_mut_param =
                        param_name == "self" && matches!(ty, Ty::Class(_) | Ty::Actor(_));
                    self.mutability_env.insert(*param_id, is_mut_param);
                    self.env_insert(*param_id, ty.clone());
                    self.local_types.insert(*param_id, ty);
                    let param_span = self.name_spans.get(param_id).copied().unwrap_or(*span);
                    self.declared_bindings
                        .push((*param_id, param_name.to_string(), param_span));
                    self.initialized_bindings.insert(*param_id);
                }
                let ret_ty = if let Some(rty) = &return_type {
                    self.resolve_type(rty)?
                } else {
                    Ty::Void
                };

                let returns_exhaustively = self.check_exhaustive_return(body);
                let requires_return = ret_ty != Ty::Void
                    && ret_ty != Ty::Never
                    && !matches!(ret_ty, Ty::Future(ref inner) if **inner == Ty::Void || **inner == Ty::Never);
                if !returns_exhaustively && requires_return {
                    self.reporter.report(Diagnostic::error(format!("Function '{}' expects to return {}, but does not exhaustively return a value", name, self.display_ty(&ret_ty)))
                        .with_span(*span)
                        .with_code(ErrorCode::NonExhaustiveReturn));
                }

                let mut expected_block_ret = ret_ty.clone();
                let prev_async = self.in_async_context;
                let prev_unsafe = self.in_unsafe_context;
                let prev_used = self.unsafe_used;
                self.in_unsafe_context = *is_unsafe;
                self.unsafe_used = false;
                if *is_async {
                    self.in_async_context = true;
                    if let Ty::Future(inner_ty) = &ret_ty {
                        expected_block_ret = (**inner_ty).clone();
                    } else {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "Async function '{}' must return Future<T>",
                                name
                            ))
                            .with_span(*span)
                            .with_code(ErrorCode::TypeMismatch),
                        );
                    }
                }

                let prev_ret = self.current_return_ty.take();
                self.current_return_ty = Some(expected_block_ret.clone());
                self.collect_captured_vars_in_block(body);

                self.check_block(body, Some(&expected_block_ret))?;

                self.current_return_ty = prev_ret;
                self.in_async_context = prev_async;
                self.in_unsafe_context = prev_unsafe;
                self.unsafe_used = prev_used;
                self.current_fn_name = prev_fn;
                self.pop_env_scope(outer_env);
                Ok(())
            }
            Decl::Actor {
                id,
                generic_params,
                fields,
                methods,
                ..
            } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                self.env.insert(*id, Ty::Actor(*id));
                let mut sendable_err: Option<String> = None;
                for field in fields {
                    if let Ok(field_ty) = self.resolve_type(&field.ty)
                        && !self.is_sendable(&field_ty)
                    {
                        let msg = format!(
                            "Actor field '{}' has non-Sendable type '{}'",
                            field.name.as_str(),
                            self.display_ty(&field_ty)
                        );
                        self.reporter.report(
                            pace_errors::Diagnostic::error(msg.clone())
                                .with_span(field.ty.span())
                                .with_hint("Actor fields must be Sendable (primitives, string, actor, Sendable struct/enum, or Optional/Result/Future of Sendable)."),
                        );
                        if sendable_err.is_none() {
                            sendable_err = Some(msg);
                        }
                    }
                }
                for method in methods {
                    if let Decl::Function {
                        name: mname,
                        params,
                        return_type,
                        ..
                    } = method
                    {
                        for (_, pname, pty) in params {
                            if pname.as_str() == "self" {
                                continue;
                            }
                            if let Ok(param_ty) = self.resolve_type(pty)
                                && !self.is_sendable(&param_ty)
                            {
                                let msg = format!(
                                    "Actor method '{}' parameter '{}' has non-Sendable type '{}'",
                                    mname,
                                    pname,
                                    self.display_ty(&param_ty)
                                );
                                self.reporter.report(
                                    pace_errors::Diagnostic::error(msg.clone())
                                        .with_span(pty.span())
                                        .with_hint("Actor boundaries only accept Sendable types (primitives, string, actor, Sendable struct/enum, or Optional/Result/Future of Sendable)."),
                                );
                                if sendable_err.is_none() {
                                    sendable_err = Some(msg);
                                }
                            }
                        }
                        if let Some(rty) = return_type
                            && let Ok(ret_ty) = self.resolve_type(rty)
                            && !self.is_sendable(&ret_ty)
                        {
                            let msg = format!(
                                "Actor method '{}' returns non-Sendable type '{}'",
                                mname,
                                self.display_ty(&ret_ty)
                            );
                            self.reporter.report(
                                pace_errors::Diagnostic::error(msg.clone())
                                    .with_span(rty.span())
                                    .with_hint("Actor boundaries only accept Sendable types (primitives, string, actor, Sendable struct/enum, or Optional/Result/Future of Sendable)."),
                            );
                            if sendable_err.is_none() {
                                sendable_err = Some(msg);
                            }
                        }
                    }
                }
                let prev_actor = self.in_actor_context;
                self.in_actor_context = true;
                let methods_res = self.check_methods(methods);
                self.in_actor_context = prev_actor;
                if let Some(err) = sendable_err {
                    return Err(err);
                }
                methods_res
            }
            Decl::Trait { generic_params, .. } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                // Trait methods are static mixins. They are typechecked
                // when they are injected into a Class or Struct.
                Ok(())
            }
            Decl::Extension {
                generic_params,
                methods,
                ..
            } => {
                if let Some(gp) = generic_params {
                    self.mark_generic_params_imports_used(gp);
                    return Ok(());
                }
                self.check_methods(methods)
            }
            Decl::TypeAlias {
                generic_params, ty, ..
            } => {
                if generic_params.is_none() {
                    self.resolve_type(ty).map_err(|e| {
                        self.reporter
                            .report(pace_errors::Diagnostic::error(e).with_span(ty.span()));
                        "Type alias resolution failed".to_string()
                    })?;
                }
                Ok(())
            }
        }
    }

    fn check_methods(&mut self, methods: &[Decl]) -> Result<(), String> {
        let mut first_err: Option<String> = None;
        for method in methods {
            if let Err(e) = self.check_decl(method)
                && first_err.is_none()
            {
                first_err = Some(e);
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
