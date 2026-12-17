use std::collections::HashSet;

use pace_hir::{Decl, HirId};
use pace_ty::Ty;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::Backend;
use crate::find_node;

impl Backend {
    pub(crate) async fn completion_impl(
        &self,
        params: CompletionParams,
    ) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri.to_string();
        let position = params.text_document_position.position;
        let mut items = Vec::new();

        if let Some(ide) = self.analyze_for_ide(&uri, false).await {
            let doc_map = if let Some((ast, sm, _, _)) = self.analyze_uri(&uri).await {
                collect_doc_map(&ast, &sm)
            } else {
                std::collections::HashMap::new()
            };
            let text = &ide.text;
            let offset = find_node::position_to_offset(text, position);
            let before = &text[..offset.min(text.len())];
            let trimmed_ident =
                before.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
            if trimmed_ident.ends_with('@') {
                return Ok(Some(CompletionResponse::Array(annotation_completions())));
            }

            let tc = &ide.tc;
            let hir = &ide.hir;
            let file_id = ide.file_id;

            let before_ident = trimmed_ident.trim_end();
            let is_optional_chain = before_ident.ends_with("?.");
            let is_dot_completion = before_ident.ends_with('.');

            if is_dot_completion {
                let dot_len = if is_optional_chain { 2 } else { 1 };
                let dot_start = before_ident.len() - dot_len;
                let recv_str = before_ident[..dot_start].trim_end();
                let recv_end = recv_str.len();

                // 1. Check if receiver is a module alias (e.g. `std_io.`)
                let recv_ident = recv_str
                    .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or("");
                let is_bare_ident = !recv_ident.is_empty()
                    && recv_str.ends_with(recv_ident)
                    && (recv_str.len() == recv_ident.len()
                        || !recv_str.as_bytes()[recv_str.len() - recv_ident.len() - 1]
                            .is_ascii_alphanumeric());

                if is_bare_ident
                    && let Some(mod_items) = module_alias_completions(hir, tc, file_id, recv_ident)
                {
                    return Ok(Some(CompletionResponse::Array(mod_items)));
                }

                // 2. Resolve receiver expression type from HIR/TypeChecker
                let mut resolved_ty: Option<Ty> = None;
                if recv_end > 0 {
                    if recv_str.ends_with(')') {
                        let mut best_len = usize::MAX;
                        for (cspan, cty) in &tc.function_calls {
                            if cspan.file_id == file_id
                                && (recv_end - 1) >= cspan.start as usize
                                && recv_end <= cspan.end as usize
                            {
                                let len = cspan.end.saturating_sub(cspan.start) as usize;
                                if len < best_len
                                    && let Ty::Function(_, ret) | Ty::Closure(_, ret) = cty
                                {
                                    best_len = len;
                                    resolved_ty = Some((**ret).clone());
                                }
                            }
                        }
                    }
                    if resolved_ty.is_none()
                        && let Some(id) =
                            find_node::find_ident_at_offset(hir, file_id, recv_end - 1)
                    {
                        resolved_ty = tc.local_types.get(&id).or_else(|| tc.env.get(&id)).cloned();
                    }
                    // Fallback for literal receivers like `"hi".` when trailing `.` prevented full expr check
                    if resolved_ty.is_none() {
                        if recv_str.ends_with('"') {
                            resolved_ty = Some(Ty::String);
                        } else if is_bare_ident {
                            // Fallback: look up binding by name in current scope
                            let scope_span = enclosing_scope_span(hir, file_id, offset);
                            for (bid, bname, bspan) in &tc.declared_bindings {
                                if bname == recv_ident
                                    && bspan.file_id == file_id
                                    && bspan.start as usize <= offset
                                    && scope_span.is_none_or(|s| {
                                        bspan.start >= s.start && bspan.end <= s.end
                                    })
                                {
                                    resolved_ty = tc
                                        .local_types
                                        .get(bid)
                                        .or_else(|| tc.env.get(bid))
                                        .cloned();
                                    break;
                                }
                            }
                        }
                    }
                }

                if let Some(mut ty) = resolved_ty {
                    if let Ty::Optional(inner) = ty {
                        ty = *inner;
                    }
                    collect_type_completions(hir, tc, file_id, offset, &ty, &mut items);
                }
            } else {
                // Scope-aware local + top-level completions
                let scope_span = enclosing_scope_span(hir, file_id, offset);
                let mut seen = HashSet::new();

                for (id, name, span) in &tc.declared_bindings {
                    if span.file_id != file_id || span.start as usize > offset {
                        continue;
                    }
                    let in_scope = match scope_span {
                        Some(s) => span.start >= s.start && span.end <= s.end,
                        None => true,
                    };
                    if !in_scope || !seen.insert(name.clone()) {
                        continue;
                    }
                    let detail = tc
                        .local_types
                        .get(id)
                        .or_else(|| tc.env.get(id))
                        .map(|ty| tc.display_ty(ty))
                        .unwrap_or_else(|| "Local Variable".to_string());
                    items.push(CompletionItem {
                        label: name.clone(),
                        kind: Some(CompletionItemKind::VARIABLE),
                        detail: Some(detail),
                        ..Default::default()
                    });
                }

                // Add top-level declarations and import aliases from the current file
                for module in hir.modules.values() {
                    if module.file_id != file_id {
                        continue;
                    }
                    for decl in &module.declarations {
                        match decl {
                            Decl::Import { path, alias, .. } => {
                                let label = alias
                                    .as_ref()
                                    .map(|a| a.to_string())
                                    .or_else(|| path.last().map(|p| p.to_string()));
                                if let Some(l) = label
                                    && seen.insert(l.clone())
                                {
                                    items.push(CompletionItem {
                                        label: l,
                                        kind: Some(CompletionItemKind::MODULE),
                                        detail: Some("module".to_string()),
                                        ..Default::default()
                                    });
                                }
                            }
                            Decl::Function { name, span, .. } if seen.insert(name.to_string()) => {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::FUNCTION),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            Decl::Class { name, span, .. } | Decl::Actor { name, span, .. }
                                if seen.insert(name.to_string()) =>
                            {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::CLASS),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            Decl::Struct { name, span, .. } if seen.insert(name.to_string()) => {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::STRUCT),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            Decl::Enum { name, span, .. } if seen.insert(name.to_string()) => {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::ENUM),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            Decl::Trait { name, span, .. } if seen.insert(name.to_string()) => {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::INTERFACE),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            Decl::TypeAlias { name, span, .. } if seen.insert(name.to_string()) => {
                                items.push(CompletionItem {
                                    label: name.to_string(),
                                    kind: Some(CompletionItemKind::TYPE_PARAMETER),
                                    documentation: crate::hover::doc_for_span(
                                        &ide.source_map,
                                        *span,
                                    ),
                                    ..Default::default()
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }

            for item in &mut items {
                if item.documentation.is_none()
                    && let Some(doc) = doc_map.get(&item.label)
                {
                    item.documentation = Some(Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: doc.clone(),
                    }));
                }
            }
        }

        Ok(Some(CompletionResponse::Array(items)))
    }
}

fn collect_doc_map(
    ast: &pace_ast::Program,
    source_map: &pace_span::SourceMap,
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for module in ast.modules.values() {
        let Some(src) = source_map.get_source(module.file_id) else {
            continue;
        };
        for decl in &module.declarations {
            let (name, span) = match decl {
                pace_ast::Decl::Function { name, span, .. }
                | pace_ast::Decl::Class { name, span, .. }
                | pace_ast::Decl::Struct { name, span, .. }
                | pace_ast::Decl::Actor { name, span, .. }
                | pace_ast::Decl::Trait { name, span, .. }
                | pace_ast::Decl::Enum { name, span, .. }
                | pace_ast::Decl::TypeAlias { name, span, .. }
                | pace_ast::Decl::Let { name, span, .. }
                | pace_ast::Decl::Var { name, span, .. }
                | pace_ast::Decl::Const { name, span, .. } => (name.name.to_string(), *span),
                _ => continue,
            };
            if let Some(doc) = pace_driver::doc::extract_doc_comment(
                src,
                &module.comments,
                module.file_id,
                span.start as usize,
            ) {
                map.entry(name).or_insert(doc);
            }
            match decl {
                pace_ast::Decl::Class {
                    fields, methods, ..
                }
                | pace_ast::Decl::Struct {
                    fields, methods, ..
                }
                | pace_ast::Decl::Actor {
                    fields, methods, ..
                } => {
                    for f in fields {
                        if let Some(doc) = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            module.file_id,
                            f.name.span.start as usize,
                        ) {
                            map.entry(f.name.name.to_string()).or_insert(doc);
                        }
                    }
                    for m in methods {
                        if let pace_ast::Decl::Function {
                            name: mname,
                            span: mspan,
                            ..
                        } = m
                            && let Some(doc) = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                module.file_id,
                                mspan.start as usize,
                            )
                        {
                            map.entry(mname.name.to_string()).or_insert(doc);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    map
}

fn enclosing_scope_span(
    hir: &pace_hir::Program,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<pace_span::Span> {
    for module in hir.modules.values() {
        if module.file_id != file_id {
            continue;
        }
        for decl in &module.declarations {
            match decl {
                Decl::Function { span, .. }
                    if offset >= span.start as usize && offset <= span.end as usize =>
                {
                    return Some(*span);
                }
                Decl::Class { methods, .. }
                | Decl::Struct { methods, .. }
                | Decl::Actor { methods, .. }
                | Decl::Trait { methods, .. } => {
                    for m in methods {
                        if let Decl::Function { span, .. } = m
                            && offset >= span.start as usize
                            && offset <= span.end as usize
                        {
                            return Some(*span);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn is_inside_type_def(
    hir: &pace_hir::Program,
    file_id: pace_span::FileId,
    offset: usize,
    type_id: HirId,
) -> bool {
    for module in hir.modules.values() {
        if module.file_id != file_id {
            continue;
        }
        for decl in &module.declarations {
            match decl {
                Decl::Class { id, span, .. }
                | Decl::Struct { id, span, .. }
                | Decl::Actor { id, span, .. }
                    if *id == type_id
                        && offset >= span.start as usize
                        && offset <= span.end as usize =>
                {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

fn is_method_private(hir: &pace_hir::Program, type_id: HirId, method_name: &str) -> bool {
    for module in hir.modules.values() {
        for decl in &module.declarations {
            match decl {
                Decl::Class { id, methods, .. }
                | Decl::Struct { id, methods, .. }
                | Decl::Actor { id, methods, .. }
                    if *id == type_id =>
                {
                    for m in methods {
                        if let Decl::Function {
                            name, is_private, ..
                        } = m
                            && name.as_str() == method_name
                        {
                            return *is_private;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn module_alias_completions(
    hir: &pace_hir::Program,
    tc: &pace_ty::TypeChecker,
    file_id: pace_span::FileId,
    ident: &str,
) -> Option<Vec<CompletionItem>> {
    let mut target_module_name: Option<String> = None;
    for module in hir.modules.values() {
        if module.file_id != file_id {
            continue;
        }
        for decl in &module.declarations {
            if let Decl::Import { path, alias, .. } = decl {
                let bound_name = alias
                    .as_ref()
                    .map(|a| a.to_string())
                    .or_else(|| path.last().map(|p| p.to_string()));
                if bound_name.as_deref() == Some(ident) {
                    let mod_key = path
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(".");
                    target_module_name = Some(mod_key);
                    break;
                }
            }
        }
    }
    let mod_key = target_module_name?;
    let target_mod = hir.modules.get(&pace_span::intern(&mod_key)).or_else(|| {
        hir.modules
            .iter()
            .find(|(k, _)| k.as_str() == mod_key || k.as_str().ends_with(&format!(".{}", mod_key)))
            .map(|(_, m)| m)
    })?;

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for decl in &target_mod.declarations {
        match decl {
            Decl::Function {
                name, is_private, ..
            } if !*is_private && seen.insert(name.to_string()) => {
                let detail = tc.env.values().find_map(|_| None::<String>);
                items.push(CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::FUNCTION),
                    detail,
                    ..Default::default()
                });
            }
            Decl::Class {
                name, is_private, ..
            }
            | Decl::Actor {
                name, is_private, ..
            } if !*is_private && seen.insert(name.to_string()) => {
                items.push(CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::CLASS),
                    ..Default::default()
                });
            }
            Decl::Struct {
                name, is_private, ..
            } if !*is_private && seen.insert(name.to_string()) => {
                items.push(CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::STRUCT),
                    ..Default::default()
                });
            }
            Decl::Enum {
                name, is_private, ..
            } if !*is_private && seen.insert(name.to_string()) => {
                items.push(CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::ENUM),
                    ..Default::default()
                });
            }
            Decl::Const {
                name, is_private, ..
            }
            | Decl::Let {
                name, is_private, ..
            }
            | Decl::Var {
                name, is_private, ..
            } if !*is_private && seen.insert(name.to_string()) => {
                items.push(CompletionItem {
                    label: name.to_string(),
                    kind: Some(CompletionItemKind::CONSTANT),
                    ..Default::default()
                });
            }
            _ => {}
        }
    }
    Some(items)
}

fn collect_type_completions(
    hir: &pace_hir::Program,
    tc: &pace_ty::TypeChecker,
    file_id: pace_span::FileId,
    offset: usize,
    ty: &Ty,
    items: &mut Vec<CompletionItem>,
) {
    let mut seen = HashSet::new();

    let push_fields = |fields: &[pace_ty::ResolvedField],
                       allow_private: bool,
                       seen: &mut HashSet<String>,
                       items: &mut Vec<CompletionItem>| {
        for pace_ty::ResolvedField {
            name: fname,
            ty: fty,
            is_private,
            ..
        } in fields
        {
            if *is_private && !allow_private {
                continue;
            }
            if !seen.insert(fname.clone()) {
                continue;
            }
            items.push(CompletionItem {
                label: fname.clone(),
                kind: Some(CompletionItemKind::FIELD),
                detail: Some(tc.display_ty(fty)),
                ..Default::default()
            });
        }
    };

    let push_methods = |type_id: HirId,
                        allow_private: bool,
                        seen: &mut HashSet<String>,
                        items: &mut Vec<CompletionItem>| {
        if let Some(type_name) = tc
            .named_types
            .iter()
            .find_map(|(k, &(vid, _))| if vid == type_id { Some(k) } else { None })
        {
            let prefix = format!("{}_", type_name);
            for (mname, mty) in &tc.methods_env {
                if let Some(short) = mname.strip_prefix(&prefix) {
                    if !allow_private && is_method_private(hir, type_id, short) {
                        continue;
                    }
                    if !seen.insert(short.to_string()) {
                        continue;
                    }
                    items.push(CompletionItem {
                        label: short.to_string(),
                        kind: Some(CompletionItemKind::METHOD),
                        detail: Some(tc.display_ty(mty)),
                        ..Default::default()
                    });
                }
            }
        }
    };

    match ty {
        Ty::Struct(sid) => {
            let allow_private = is_inside_type_def(hir, file_id, offset, *sid);
            if let Some(fields) = tc.struct_defs.get(sid) {
                push_fields(fields, allow_private, &mut seen, items);
            }
            push_methods(*sid, allow_private, &mut seen, items);
        }
        Ty::Class(cid) | Ty::Actor(cid) => {
            let is_actor = matches!(ty, Ty::Actor(_));
            let mut cur = Some(*cid);
            let mut visited = HashSet::new();
            while let Some(id) = cur {
                if !visited.insert(id) {
                    break;
                }
                let allow_private = is_inside_type_def(hir, file_id, offset, id);
                if !is_actor && let Some(fields) = tc.class_defs.get(&id) {
                    push_fields(fields, allow_private, &mut seen, items);
                }
                push_methods(id, allow_private, &mut seen, items);
                cur = tc.class_parents.get(&id).copied();
            }
        }
        Ty::Enum(eid) => {
            if let Some(variants) = tc.enum_defs.get(eid) {
                for variant in variants {
                    let detail = match &variant.fields {
                        Some(payload) if !payload.is_empty() => {
                            let ps: Vec<String> =
                                payload.iter().map(|(n, _)| n.to_string()).collect();
                            format!("({})", ps.join(", "))
                        }
                        _ => "enum variant".to_string(),
                    };
                    items.push(CompletionItem {
                        label: variant.name.to_string(),
                        kind: Some(CompletionItemKind::ENUM_MEMBER),
                        detail: Some(detail),
                        ..Default::default()
                    });
                }
            }
            push_methods(*eid, false, &mut seen, items);
        }
        Ty::Result(ok_ty, err_ty) => {
            let ok_s = tc.display_ty(ok_ty);
            let err_s = tc.display_ty(err_ty);
            for (label, detail) in [
                ("isOk", "() -> bool".to_string()),
                ("isError", "() -> bool".to_string()),
                ("toOptional", format!("() -> {}?", ok_s)),
                ("unwrapOr", format!("({}) -> {}", ok_s, ok_s)),
            ] {
                let _ = &err_s;
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(CompletionItemKind::METHOD),
                    detail: Some(detail),
                    ..Default::default()
                });
            }
        }
        Ty::CStr => {
            for (label, detail) in [
                ("isNull", "() -> bool"),
                ("byteLen", "() -> int"),
                ("toString", "() -> string"),
                ("asPtr", "() -> Ptr"),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(CompletionItemKind::METHOD),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        t if t.is_numeric() => {
            items.push(CompletionItem {
                label: "toInt".to_string(),
                kind: Some(CompletionItemKind::METHOD),
                detail: Some("() -> int".to_string()),
                ..Default::default()
            });
            items.push(CompletionItem {
                label: "toFloat".to_string(),
                kind: Some(CompletionItemKind::METHOD),
                detail: Some("() -> float".to_string()),
                ..Default::default()
            });
        }
        Ty::Ptr(inner) => {
            let inner_s = tc.display_ty(inner);
            for (label, detail) in [
                ("isNull", "() -> bool".to_string()),
                ("read", format!("() -> {}", inner_s)),
                ("write", format!("({}) -> Unit", inner_s)),
                ("offset", format!("(int) -> Ptr<{}>", inner_s)),
                ("free", "() -> Unit".to_string()),
                ("readPtr", "() -> Ptr".to_string()),
                ("writePtr", "(Ptr) -> Unit".to_string()),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(CompletionItemKind::METHOD),
                    detail: Some(detail),
                    ..Default::default()
                });
            }
        }
        Ty::List(_) => {
            for (label, detail, is_prop) in [
                ("len", "() -> int", false),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("first", "T?", true),
                ("last", "T?", true),
                ("push", "(T) -> Unit", false),
                ("add", "(T) -> Unit", false),
                ("pop", "() -> T?", false),
                ("insert", "(int, T) -> Unit", false),
                ("removeAt", "(int) -> T", false),
                ("contains", "(T) -> bool", false),
                ("indexOf", "(T) -> int", false),
                ("slice", "(int, int) -> List<T>", false),
                ("reversed", "() -> List<T>", false),
                ("join", "(string) -> string", false),
                ("clear", "() -> Unit", false),
                ("forEach", "((T) -> Unit) -> Unit", false),
                ("map", "((T) -> U) -> List<U>", false),
                ("filter", "((T) -> bool) -> List<T>", false),
                ("find", "((T) -> bool) -> T?", false),
                ("any", "((T) -> bool) -> bool", false),
                ("every", "((T) -> bool) -> bool", false),
                ("reduce", "(U, (U, T) -> U) -> U", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        Ty::Map(_, _) => {
            for (label, detail, is_prop) in [
                ("len", "() -> int", false),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("get", "(K) -> V?", false),
                ("set", "(K, V) -> Unit", false),
                ("has", "(K) -> bool", false),
                ("containsKey", "(K) -> bool", false),
                ("getOrDefault", "(K, V) -> V", false),
                ("remove", "(K) -> bool", false),
                ("keys", "() -> List<K>", false),
                ("values", "() -> List<V>", false),
                ("forEach", "((K, V) -> Unit) -> Unit", false),
                ("clear", "() -> Unit", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        Ty::Set(_) => {
            for (label, detail, is_prop) in [
                ("len", "() -> int", false),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("add", "(T) -> bool", false),
                ("has", "(T) -> bool", false),
                ("contains", "(T) -> bool", false),
                ("remove", "(T) -> bool", false),
                ("clear", "() -> Unit", false),
                ("toList", "() -> List<T>", false),
                ("union", "(Set<T>) -> Set<T>", false),
                ("intersection", "(Set<T>) -> Set<T>", false),
                ("difference", "(Set<T>) -> Set<T>", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        Ty::String => {
            for (label, detail, is_prop) in [
                ("len", "() -> int", false),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("contains", "(string) -> bool", false),
                ("startsWith", "(string) -> bool", false),
                ("endsWith", "(string) -> bool", false),
                ("indexOf", "(string) -> int", false),
                ("trim", "() -> string", false),
                ("slice", "(int, int) -> string", false),
                ("replace", "(string, string) -> string", false),
                ("toLower", "() -> string", false),
                ("toUpper", "() -> string", false),
                ("split", "(string) -> List<string>", false),
                ("toInt", "() -> Result<int, string>", false),
                ("toFloat", "() -> Result<float, string>", false),
                ("charAt", "(int) -> string?", false),
                ("chars", "() -> List<string>", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        Ty::Bytes => {
            for (label, detail, is_prop) in [
                ("len", "int", true),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("get", "(int) -> int", false),
                ("set", "(int, int) -> Unit", false),
                ("push", "(int) -> Unit", false),
                ("append", "(Bytes) -> Unit", false),
                ("concat", "(Bytes) -> Bytes", false),
                ("slice", "(int, int) -> Bytes", false),
                ("toString", "() -> string", false),
                ("toList", "() -> List<int>", false),
                ("asPtr", "() -> Ptr<uint8>", false),
                ("clear", "() -> Unit", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        Ty::StringBuilder => {
            for (label, detail, is_prop) in [
                ("len", "() -> int", false),
                ("isEmpty", "bool", true),
                ("isNotEmpty", "bool", true),
                ("append", "(string) -> Unit", false),
                ("appendLine", "(string) -> Unit", false),
                ("appendInt", "(int) -> Unit", false),
                ("appendFloat", "(float) -> Unit", false),
                ("appendBool", "(bool) -> Unit", false),
                ("toString", "() -> string", false),
                ("clear", "() -> Unit", false),
            ] {
                items.push(CompletionItem {
                    label: label.to_string(),
                    kind: Some(if is_prop {
                        CompletionItemKind::PROPERTY
                    } else {
                        CompletionItemKind::METHOD
                    }),
                    detail: Some(detail.to_string()),
                    ..Default::default()
                });
            }
        }
        _ => {}
    }

    for ext in &tc.extensions {
        if !tc.is_extension_visible_in_current_module(ext) {
            continue;
        }
        if ext.resolved_target_ty.as_ref() != Some(ty) {
            continue;
        }
        for m in &ext.methods {
            if m.is_static || !seen.insert(m.short_name.clone()) {
                continue;
            }
            items.push(CompletionItem {
                label: m.short_name.clone(),
                kind: Some(CompletionItemKind::METHOD),
                detail: Some(tc.display_ty(&m.fn_ty)),
                ..Default::default()
            });
        }
    }
}

pub(crate) fn annotation_completions() -> Vec<CompletionItem> {
    [
        ("deprecated", "Mark a symbol as deprecated"),
        ("inline", "Hint to inline this function"),
        ("link", "Link against a C library (e.g. @link(\"sqlite3\"))"),
    ]
    .into_iter()
    .map(|(label, doc)| CompletionItem {
        label: label.to_string(),
        kind: Some(CompletionItemKind::KEYWORD),
        detail: Some(format!("@{}", label)),
        documentation: Some(Documentation::String(doc.to_string())),
        ..Default::default()
    })
    .collect()
}
