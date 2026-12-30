mod decl;
mod expr;
mod generics;
mod program;
mod stmt;
mod types;

pub use generics::substitute_type;

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedField {
    pub name: String,
    pub ty: crate::ty::Ty,
    pub is_mut: bool,
    pub is_private: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VTableEntry {
    pub name: String,
    pub ty: crate::ty::Ty,
    pub mangled_name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TypeLayout {
    pub repr_c: bool,
    pub packed: bool,
    pub align: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeprecationInfo {
    pub message: Option<String>,
    pub since: Option<String>,
    pub replace: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedMethod {
    pub name: String,
    pub ty: crate::ty::Ty,
    pub mangled_name: String,
    pub is_override: bool,
    pub is_static: bool,
    pub is_private: bool,
    pub span: pace_span::Span,
}

use pace_hir::{Decl, HirId};
use std::collections::{HashMap, HashSet};

use crate::ty::Ty;

use pace_errors::Reporter;

#[derive(Debug, Clone)]
pub struct ImportSpec {
    pub target_module: String,
    pub filter: Option<pace_hir::ImportFilter>,
    pub is_export: bool,
    pub span: pace_span::Span,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleScope {
    pub visible_symbols: HashMap<String, String>, // e.g. "test_operators" -> "operators::test_operators"
    pub exported_symbols: HashMap<String, String>,
    pub imported_symbols: HashSet<String>,
    pub private_symbols: HashSet<String>,
    pub aliases: HashMap<String, (String, Option<pace_hir::ImportFilter>)>, // e.g. "op" -> ("operators", filter)
    pub alias_spans: HashMap<String, pace_span::Span>,
    pub import_decls: Vec<(String, String, pace_span::Span, bool)>,
    pub symbol_import_spans: HashMap<String, Vec<pace_span::Span>>,
    pub wildcard_imports: Vec<ImportSpec>,
}

#[derive(Debug, Clone)]
pub struct ExtensionMethodInfo {
    pub short_name: String,
    pub mangled_fn_name: String,
    pub fn_ty: Ty,
    pub is_static: bool,
    pub is_private: bool,
    pub span: pace_span::Span,
}

#[derive(Debug, Clone)]
pub struct ExtensionDef {
    pub id: HirId,
    pub name: Option<String>,
    pub mangled_name: Option<String>,
    pub module_name: String,
    pub is_private: bool,
    pub generic_params: Option<pace_hir::GenericParams>,
    pub target_type: pace_ast::Type,
    pub resolved_target_ty: Option<Ty>,
    pub with_traits: Vec<String>,
    pub methods: Vec<ExtensionMethodInfo>,
    pub decl: Decl,
    pub span: pace_span::Span,
}

pub struct TypeChecker {
    pub env: HashMap<HirId, Ty>,
    pub mutability_env: HashMap<HirId, bool>, // true = mutable, false = immutable
    pub loop_depth: usize,
    pub in_defer_depth: usize,
    pub next_id: u32,
    pub methods_env: HashMap<String, Ty>,
    pub methods_privacy: HashMap<String, bool>,
    pub fn_param_names: HashMap<String, Vec<String>>,
    pub fn_param_defaults: HashMap<String, Vec<Option<pace_hir::Expr>>>,
    pub global_functions: HashMap<String, Ty>,
    pub global_vars: HashMap<String, Ty>,
    pub struct_defs: HashMap<HirId, Vec<ResolvedField>>,
    pub class_defs: HashMap<HirId, Vec<ResolvedField>>,
    pub class_parents: HashMap<HirId, HirId>,
    pub class_vtables: HashMap<HirId, Vec<VTableEntry>>,
    pub enum_defs: HashMap<HirId, Vec<pace_hir::EnumVariant>>,
    pub trait_defs: HashMap<String, Decl>,
    pub trait_id_to_name: HashMap<HirId, String>,
    pub trait_methods: HashMap<HirId, Vec<(String, Ty)>>,
    pub type_trait_ids: HashMap<HirId, Vec<HirId>>,
    pub extensions: Vec<ExtensionDef>,
    pub extension_names: HashMap<String, HirId>,
    pub static_fields_env: HashMap<String, Ty>,
    pub static_fields_privacy: HashMap<String, bool>, // format: "{class_name}_{field_name}"
    pub const_env: HashMap<String, Ty>,
    pub named_types: HashMap<String, (HirId, u8)>, // maps mangled name to (HirId, 0=struct, 1=class, 2=enum)
    pub tuple_structs: HashMap<String, HirId>,
    pub next_tuple_id: u32,
    pub resolved_tuple_ids: HashMap<pace_span::Span, HirId>,
    pub type_aliases: HashMap<String, (Option<pace_hir::GenericParams>, pace_ast::Type, String)>,
    pub(super) alias_type_params: HashMap<String, Ty>,
    pub(super) expanding_aliases: Vec<String>,
    pub display_names: HashMap<String, String>,
    pub generic_templates: HashMap<String, Decl>,
    pub generic_template_modules: HashMap<String, String>,
    pub generic_templates_by_id: HashMap<HirId, String>,
    pub implemented_traits: HashMap<HirId, Vec<String>>,
    pub current_expected_ty: Option<Ty>,
    pub current_return_ty: Option<Ty>,
    pub is_inferring_return_ty: bool,
    pub current_fn_name: Option<String>,
    pub current_module: Option<String>,
    pub module_scopes: HashMap<String, ModuleScope>,
    pub resolved_global_names: HashMap<HirId, String>,
    pub declared_bindings: Vec<(HirId, String, pace_span::Span)>,
    pub used_bindings: std::collections::HashSet<HirId>,
    pub used_bindings_by_name: std::collections::HashSet<String>,
    pub used_import_spans: std::sync::RwLock<HashSet<(String, pace_span::Span)>>,
    pub exported_bindings: std::collections::HashSet<HirId>,
    pub initialized_bindings: std::collections::HashSet<HirId>,
    pub narrowed_ident_spans: std::collections::HashSet<pace_span::Span>,
    pub narrowed_ident_types: HashMap<pace_span::Span, Ty>,
    pub resolved_type_casts: HashMap<pace_span::Span, Ty>,
    pub closure_param_hints: Option<Vec<Ty>>,
    pub captured_vars: std::collections::HashSet<HirId>,
    pub local_types: HashMap<HirId, Ty>, // Persisted types of all variables
    pub instantiated_generics: Vec<Decl>,
    pub defer_generic_body_checks: bool,
    pub pending_generic_checks: Vec<(Decl, Option<String>)>,
    pub symbol_references: HashMap<HirId, Vec<pace_span::Span>>,
    pub inlay_hints: Vec<(pace_span::Span, String)>,
    pub function_calls: Vec<(pace_span::Span, Ty)>,
    pub hover_info: HashMap<pace_span::Span, String>,
    pub definition_info: HashMap<pace_span::Span, pace_span::Span>,
    pub resolved_member_methods: HashMap<pace_span::Span, String>,
    pub resolved_extension_wrappers: HashSet<pace_span::Span>,
    pub resolved_dyn_methods: HashMap<pace_span::Span, (HirId, usize)>,
    pub global_spans: HashMap<String, pace_span::Span>,
    pub name_spans: HashMap<HirId, pace_span::Span>,
    pub reporter: Reporter,
    pub extern_fn_ids: HashSet<HirId>,
    pub extern_fn_names: HashSet<String>,
    pub unsafe_fn_ids: HashSet<HirId>,
    pub unsafe_fn_names: HashSet<String>,
    pub deprecated_symbols: HashMap<String, DeprecationInfo>,
    pub repr_c_structs: HashSet<HirId>,
    pub type_layouts: HashMap<HirId, TypeLayout>,
    pub is_lib: bool,
    pub allow_missing_main: bool,
    pub in_async_context: bool,
    pub in_actor_context: bool,
    pub in_unsafe_context: bool,
    pub unsafe_used: bool,
    pub checking_direct_callee: bool,
    env_undo: Vec<(HirId, Option<Ty>)>,
}

impl Default for TypeChecker {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeChecker {
    pub fn new() -> Self {
        Self {
            env: HashMap::new(),
            mutability_env: HashMap::new(),
            methods_env: HashMap::new(),
            methods_privacy: HashMap::new(),
            fn_param_names: HashMap::new(),
            fn_param_defaults: HashMap::new(),
            global_functions: HashMap::new(),
            global_vars: HashMap::new(),
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            class_parents: HashMap::new(),
            class_vtables: HashMap::new(),
            enum_defs: HashMap::new(),
            trait_defs: HashMap::new(),
            trait_id_to_name: HashMap::new(),
            trait_methods: HashMap::new(),
            type_trait_ids: HashMap::new(),
            extensions: Vec::new(),
            extension_names: HashMap::new(),
            static_fields_env: HashMap::new(),
            static_fields_privacy: HashMap::new(),
            const_env: HashMap::new(),
            named_types: HashMap::new(),
            tuple_structs: HashMap::new(),
            next_tuple_id: 2_000_000,
            resolved_tuple_ids: HashMap::new(),
            type_aliases: HashMap::new(),
            alias_type_params: HashMap::new(),
            expanding_aliases: Vec::new(),
            display_names: HashMap::new(),
            generic_templates: HashMap::new(),
            generic_template_modules: HashMap::new(),
            generic_templates_by_id: HashMap::new(),
            implemented_traits: HashMap::new(),
            current_expected_ty: None,
            current_fn_name: None,
            current_return_ty: None,
            is_inferring_return_ty: false,
            current_module: None,
            module_scopes: HashMap::new(),
            resolved_global_names: HashMap::new(),
            declared_bindings: Vec::new(),
            used_bindings: std::collections::HashSet::new(),
            used_bindings_by_name: std::collections::HashSet::new(),
            used_import_spans: std::sync::RwLock::new(HashSet::new()),
            exported_bindings: std::collections::HashSet::new(),
            initialized_bindings: std::collections::HashSet::new(),
            narrowed_ident_spans: std::collections::HashSet::new(),
            narrowed_ident_types: HashMap::new(),
            resolved_type_casts: HashMap::new(),
            closure_param_hints: None,
            captured_vars: std::collections::HashSet::new(),
            local_types: HashMap::new(),
            instantiated_generics: Vec::new(),
            defer_generic_body_checks: false,
            pending_generic_checks: Vec::new(),
            symbol_references: HashMap::new(),
            inlay_hints: Vec::new(),
            function_calls: Vec::new(),
            hover_info: HashMap::new(),
            definition_info: HashMap::new(),
            resolved_member_methods: HashMap::new(),
            resolved_extension_wrappers: HashSet::new(),
            resolved_dyn_methods: HashMap::new(),
            extern_fn_ids: HashSet::new(),
            extern_fn_names: HashSet::new(),
            unsafe_fn_ids: HashSet::new(),
            unsafe_fn_names: HashSet::new(),
            deprecated_symbols: HashMap::new(),
            repr_c_structs: HashSet::new(),
            type_layouts: HashMap::new(),
            global_spans: HashMap::new(),
            name_spans: HashMap::new(),
            loop_depth: 0,
            in_defer_depth: 0,
            next_id: 1000000,
            reporter: Reporter::new(),
            is_lib: false,
            allow_missing_main: false,
            in_async_context: false,
            in_actor_context: false,
            in_unsafe_context: false,
            unsafe_used: false,
            checking_direct_callee: false,
            env_undo: Vec::new(),
        }
    }

    pub fn tuple_sig(elem_tys: &[Ty]) -> String {
        let mut sig = String::from("__Tuple");
        for ty in elem_tys {
            sig.push('_');
            let raw = format!("{:?}", ty);
            for ch in raw.chars() {
                if ch.is_ascii_alphanumeric() {
                    sig.push(ch);
                } else {
                    sig.push('_');
                }
            }
        }
        sig
    }

    pub fn ensure_tuple_struct(&mut self, elem_tys: &[Ty]) -> HirId {
        let sig = Self::tuple_sig(elem_tys);
        if let Some(&id) = self.tuple_structs.get(&sig) {
            return id;
        }
        let id = HirId(self.next_tuple_id);
        self.next_tuple_id += 1;
        let fields: Vec<ResolvedField> = elem_tys
            .iter()
            .enumerate()
            .map(|(i, ty)| ResolvedField {
                name: format!("_{}", i),
                ty: ty.clone(),
                is_mut: false,
                is_private: false,
            })
            .collect();
        self.struct_defs.insert(id, fields);
        self.named_types.insert(sig.clone(), (id, 0));
        self.resolved_global_names.insert(id, sig.clone());
        let nice_display = format!(
            "({})",
            elem_tys
                .iter()
                .map(|t| self.display_ty(t))
                .collect::<Vec<_>>()
                .join(", ")
        );
        self.display_names.insert(sig.clone(), nice_display);
        self.tuple_structs.insert(sig, id);
        id
    }

    pub(super) fn push_env_scope(&self) -> usize {
        self.env_undo.len()
    }

    pub(super) fn mark_import_symbol_used(&self, module_name: &str, symbol: &str) {
        if let Some(scope) = self.module_scopes.get(module_name)
            && let Some(spans) = scope.symbol_import_spans.get(symbol)
            && let Ok(mut used) = self.used_import_spans.write()
        {
            for sp in spans {
                used.insert((module_name.to_string(), *sp));
            }
        }
    }

    pub(super) fn mark_import_alias_used(&self, module_name: &str, alias: &str) {
        if let Some(scope) = self.module_scopes.get(module_name)
            && let Some(sp) = scope.alias_spans.get(alias)
            && let Ok(mut used) = self.used_import_spans.write()
        {
            used.insert((module_name.to_string(), *sp));
        }
    }

    pub(super) fn mark_ast_type_imports_used(&self, ty: &pace_ast::Type) {
        let Some(cur_mod) = self.current_module.as_deref() else {
            return;
        };
        match ty {
            pace_ast::Type::Named(ident) => {
                let name = ident.name.as_str();
                if let Some((alias, _)) = name.split_once('.') {
                    self.mark_import_alias_used(cur_mod, alias);
                } else {
                    self.mark_import_symbol_used(cur_mod, name);
                }
            }
            pace_ast::Type::Generic(base, args, _) => {
                self.mark_ast_type_imports_used(base);
                for arg in args {
                    self.mark_ast_type_imports_used(arg);
                }
            }
            pace_ast::Type::Optional(inner, _)
            | pace_ast::Type::DynTrait(inner, _)
            | pace_ast::Type::Array(inner, _, _) => {
                self.mark_ast_type_imports_used(inner);
            }
            pace_ast::Type::Tuple(elems, _) => {
                for e in elems {
                    self.mark_ast_type_imports_used(e);
                }
            }
            pace_ast::Type::Closure(params, ret, _) => {
                for p in params {
                    self.mark_ast_type_imports_used(p);
                }
                self.mark_ast_type_imports_used(ret);
            }
        }
    }

    pub(super) fn mark_generic_params_imports_used(&self, gp: &pace_hir::GenericParams) {
        for (_, bounds, default_ty) in gp {
            for b in bounds {
                self.mark_ast_type_imports_used(b);
            }
            if let Some(def) = default_ty {
                self.mark_ast_type_imports_used(def);
            }
        }
    }

    pub(super) fn require_unsafe(
        &mut self,
        msg: String,
        span: pace_span::Span,
    ) -> Result<(), String> {
        if self.in_unsafe_context {
            self.unsafe_used = true;
            Ok(())
        } else {
            self.reporter.report(
                pace_errors::Diagnostic::error(msg.clone()).with_span(span).with_hint(
                    "Wrap this operation in 'unsafe { ... }' or mark the enclosing function 'unsafe fn'",
                ),
            );
            Err(msg)
        }
    }

    pub(super) fn pop_env_scope(&mut self, mark: usize) {
        while self.env_undo.len() > mark {
            if let Some((id, prev)) = self.env_undo.pop() {
                match prev {
                    Some(ty) => {
                        self.env.insert(id, ty);
                    }
                    None => {
                        self.env.remove(&id);
                    }
                }
            }
        }
    }

    pub(super) fn env_insert(&mut self, id: HirId, ty: Ty) -> Option<Ty> {
        let prev = self.env.insert(id, ty);
        self.env_undo.push((id, prev.clone()));
        prev
    }

    pub fn generate_id(&mut self) -> pace_hir::HirId {
        let id = self.next_id;
        self.next_id += 1;
        pace_hir::HirId(id)
    }

    pub(super) fn report_err(
        &mut self,
        msg: impl Into<String>,
        span: pace_span::Span,
        code: pace_errors::ErrorCode,
    ) -> String {
        let msg = msg.into();
        self.reporter.report(
            pace_errors::Diagnostic::error(msg.clone())
                .with_span(span)
                .with_code(code),
        );
        msg
    }

    pub(super) fn report_err_with_hint(
        &mut self,
        msg: impl Into<String>,
        span: pace_span::Span,
        code: pace_errors::ErrorCode,
        hint: impl Into<String>,
    ) -> String {
        let msg = msg.into();
        self.reporter.report(
            pace_errors::Diagnostic::error(msg.clone())
                .with_span(span)
                .with_code(code)
                .with_hint(hint),
        );
        msg
    }

    pub(super) fn smart_type_mismatch_hint(&self, expected: &Ty, actual: &Ty) -> Option<String> {
        match (expected, actual) {
            (Ty::Result(ok_t, _), _) if self.is_assignable(ok_t, actual) => {
                Some("Wrap the value with 'ok(...)'".to_string())
            }
            (_, Ty::Result(ok_t, _)) if self.is_assignable(expected, ok_t) => Some(
                "Use '?' to propagate the Result or 'catch err { ... }' to handle the error"
                    .to_string(),
            ),
            (_, Ty::Optional(inner)) if self.is_assignable(expected, inner) => Some(
                "Use '?? <default>' or guard with 'if x != null' to unwrap the optional"
                    .to_string(),
            ),
            (_, Ty::Future(inner)) if self.is_assignable(expected, inner) => {
                Some("Use 'await' to unwrap the Future".to_string())
            }
            (Ty::Float, Ty::Int) => Some("Use '.toFloat()' to convert int to float".to_string()),
            (Ty::Int, Ty::Float) => Some("Use '.toInt()' to convert float to int".to_string()),
            (Ty::String, Ty::Int | Ty::Float | Ty::Bool) => {
                Some("Use '.toString()' or string interpolation \"${x}\"".to_string())
            }
            _ => None,
        }
    }

    pub(super) fn report_type_mismatch(
        &mut self,
        msg: impl Into<String>,
        span: pace_span::Span,
        expected: &Ty,
        actual: &Ty,
    ) -> String {
        let msg = msg.into();
        let mut diag = pace_errors::Diagnostic::error(msg.clone())
            .with_span(span)
            .with_code(pace_errors::ErrorCode::TypeMismatch);
        if let Some(hint) = self.smart_type_mismatch_hint(expected, actual) {
            diag = diag.with_hint(hint);
        }
        self.reporter.report(diag);
        msg
    }

    pub(super) fn suggest_similar_name<'a>(
        needle: &str,
        candidates: impl IntoIterator<Item = &'a str>,
    ) -> Option<String> {
        let mut best: Option<(&'a str, usize)> = None;
        let max_dist = (needle.len() / 2).clamp(1, 3);
        for cand in candidates {
            let d = levenshtein(needle, cand);
            if d <= max_dist && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((cand, d));
            }
        }
        best.map(|(s, _)| s.to_string())
    }

    pub(super) fn suggest_similar_member_hint(
        &self,
        needle: &str,
        type_name: &str,
        fields: &[ResolvedField],
        include_parents: Option<HirId>,
    ) -> Option<String> {
        let mut candidates: HashMap<String, String> = HashMap::new();
        for f in fields {
            if f.name.starts_with("__") {
                continue;
            }
            candidates.insert(
                f.name.clone(),
                format!("{}: {}", f.name, self.display_ty(&f.ty)),
            );
        }

        let mut prefixes = Vec::new();
        if let Some(mut cid) = include_parents {
            loop {
                let mut cname = "";
                for (name, &(nid, _)) in &self.named_types {
                    if nid == cid {
                        cname = name;
                        break;
                    }
                }
                if !cname.is_empty() {
                    prefixes.push(format!("{}_", cname));
                }
                match self.class_parents.get(&cid).copied() {
                    Some(parent) => cid = parent,
                    None => break,
                }
            }
        } else if !type_name.is_empty() {
            prefixes.push(format!("{}_", type_name));
        }

        for prefix in prefixes {
            for (mangled_key, mty) in &self.methods_env {
                if let Some(short_name) = mangled_key.strip_prefix(&prefix) {
                    if short_name.starts_with("__")
                        || short_name == "init"
                        || short_name == "deinit"
                    {
                        continue;
                    }
                    candidates
                        .entry(short_name.to_string())
                        .or_insert_with(|| self.format_fn_signature(short_name, mangled_key, mty));
                }
            }
        }

        let suggested = Self::suggest_similar_name(needle, candidates.keys().map(|s| s.as_str()))?;
        let sig = candidates.get(&suggested)?;
        Some(format!("Did you mean '{}'? Similar: {}", suggested, sig))
    }

    pub(super) fn suggest_similar_trait_method_hint(
        &self,
        needle: &str,
        trait_id: HirId,
    ) -> Option<String> {
        let methods = self.trait_methods.get(&trait_id)?;
        let candidates: HashMap<&str, String> = methods
            .iter()
            .map(|(mname, mty)| (mname.as_str(), self.format_fn_signature(mname, mname, mty)))
            .collect();
        let suggested = Self::suggest_similar_name(needle, candidates.keys().copied())?;
        let sig = candidates.get(suggested.as_str())?;
        Some(format!("Did you mean '{}'? Similar: {}", suggested, sig))
    }

    pub(super) fn extract_deprecation_info(
        annotations: &[pace_hir::HirAnnotation],
    ) -> Option<DeprecationInfo> {
        let annot = annotations
            .iter()
            .find(|a| a.name.as_str() == "deprecated")?;
        let mut message = None;
        let mut since = None;
        let mut replace = None;
        if let Some(args) = &annot.args {
            for arg in args {
                let pace_hir::Expr::StringLiteral(raw, _) = &arg.expr else {
                    continue;
                };
                let val = raw.trim_matches('"').to_string();
                match arg.label.as_deref() {
                    None if message.is_none() => message = Some(val),
                    Some("since") => since = Some(val),
                    Some("replace") => replace = Some(val),
                    _ => {}
                }
            }
        }
        Some(DeprecationInfo {
            message,
            since,
            replace,
        })
    }

    pub(super) fn emit_deprecation_warning(
        &mut self,
        symbol_name: &str,
        mangled_key: &str,
        span: pace_span::Span,
    ) {
        let Some(info) = self.deprecated_symbols.get(mangled_key).cloned() else {
            return;
        };
        let msg = match (&info.since, &info.message) {
            (Some(since), Some(m)) => {
                format!("'{}' is deprecated since {}: {}", symbol_name, since, m)
            }
            (None, Some(m)) => format!("'{}' is deprecated: {}", symbol_name, m),
            (Some(since), None) => format!("'{}' is deprecated since {}", symbol_name, since),
            (None, None) => format!("'{}' is deprecated", symbol_name),
        };
        let mut diag = pace_errors::Diagnostic::warning(msg).with_span(span);
        if let Some(repl) = info.replace {
            diag = diag.with_hint(format!("Replace with '{}'", repl)).with_fix(
                format!("Replace '{}' with '{}'", symbol_name, repl),
                span,
                repl,
            );
        }
        self.reporter.report(diag);
    }

    pub fn format_fn_signature(&self, name: &str, mangled_key: &str, ty: &Ty) -> String {
        match ty {
            Ty::Function(params, ret) | Ty::Closure(params, ret) => {
                let param_names = self.fn_param_names.get(mangled_key);
                let mut parts = Vec::with_capacity(params.len());
                for (i, pty) in params.iter().enumerate() {
                    let ty_str = self.display_ty(pty);
                    if let Some(pname) = param_names.and_then(|ns| ns.get(i)) {
                        parts.push(format!("{}: {}", pname, ty_str));
                    } else {
                        parts.push(ty_str);
                    }
                }
                format!(
                    "fn {}({}) -> {}",
                    name,
                    parts.join(", "),
                    self.display_ty(ret)
                )
            }
            _ => format!("{}: {}", name, self.display_ty(ty)),
        }
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    let mut curr = vec![0; b_bytes.len() + 1];
    for (i, &ac) in a_bytes.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &bc) in b_bytes.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (curr[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_bytes.len()]
}
