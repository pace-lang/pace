use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use pace_ast::{Decl, EnumVariant, FieldDef, GenericParam, StaticFieldDef, Type};
use pace_span::{FileId, Span};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DocPackage {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    pub items: Vec<DocItem>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DocItem {
    pub kind: String,
    pub name: String,
    pub module: String,
    pub signature: String,
    pub doc: Option<String>,
    pub file: String,
    pub line: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<DocMember>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DocMember {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub doc: Option<String>,
}

/// Extracts contiguous `///` doc comments immediately preceding `decl_start`
/// in `source` (allowing whitespace and `@annotation` lines between the last
/// `///` line and `decl_start`, but stopping on any blank line or other token).
pub fn extract_doc_comment(
    source: &str,
    comments: &[(Span, String)],
    file_id: FileId,
    decl_start: usize,
) -> Option<String> {
    let mut doc_comments: Vec<(usize, usize, &str)> = comments
        .iter()
        .filter(|(sp, text)| {
            sp.file_id == file_id && (sp.end as usize) <= decl_start && text.starts_with("///")
        })
        .map(|(sp, text)| (sp.start as usize, sp.end as usize, text.as_str()))
        .collect();
    doc_comments.sort_by_key(|(start, _, _)| *start);
    if doc_comments.is_empty() {
        return None;
    }

    let last = doc_comments.last()?;
    if !is_doc_gap_attached(source, last.1, decl_start) {
        return None;
    }

    let mut group_start_idx = doc_comments.len() - 1;
    while group_start_idx > 0 {
        let prev = doc_comments[group_start_idx - 1];
        let curr = doc_comments[group_start_idx];
        if !is_consecutive_doc_line(source, prev.1, curr.0) {
            break;
        }
        group_start_idx -= 1;
    }

    let lines: Vec<String> = doc_comments[group_start_idx..]
        .iter()
        .map(|(_, _, raw)| {
            let stripped = raw.strip_prefix("///").unwrap_or(raw);
            stripped
                .strip_prefix(' ')
                .unwrap_or(stripped)
                .trim_end()
                .to_string()
        })
        .collect();
    let joined = lines.join("\n").trim().to_string();
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn is_consecutive_doc_line(source: &str, prev_end: usize, next_start: usize) -> bool {
    let Some(gap) = source.get(prev_end..next_start) else {
        return false;
    };
    let mut newlines = 0;
    for ch in gap.chars() {
        if ch == '\n' {
            newlines += 1;
            if newlines > 1 {
                return false;
            }
        } else if !ch.is_whitespace() {
            return false;
        }
    }
    true
}

fn is_doc_gap_attached(source: &str, comment_end: usize, decl_start: usize) -> bool {
    let Some(gap) = source.get(comment_end..decl_start) else {
        return false;
    };
    let mut consecutive_newlines = 0;
    for line in gap.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consecutive_newlines += 1;
            if consecutive_newlines >= 2 {
                return false;
            }
        } else {
            consecutive_newlines = 0;
            if !trimmed.starts_with('@') {
                return false;
            }
        }
    }
    true
}

fn format_generics(generics: &Option<Vec<GenericParam>>) -> String {
    match generics {
        Some(gs) if !gs.is_empty() => {
            let inner: Vec<String> = gs.iter().map(|g| g.name.name.to_string()).collect();
            format!("<{}>", inner.join(", "))
        }
        _ => String::new(),
    }
}

fn format_ast_type(ty: &Type) -> String {
    match ty {
        Type::Named(id) => id.name.to_string(),
        Type::Generic(base, args, _) => {
            let arg_strs: Vec<String> = args.iter().map(format_ast_type).collect();
            format!("{}<{}>", format_ast_type(base), arg_strs.join(", "))
        }
        Type::Optional(inner, _) => format!("{}?", format_ast_type(inner)),
        Type::Closure(params, ret, _) => {
            let p_strs: Vec<String> = params.iter().map(format_ast_type).collect();
            format!("({}) -> {}", p_strs.join(", "), format_ast_type(ret))
        }
        Type::Tuple(elems, _) => {
            let e_strs: Vec<String> = elems.iter().map(format_ast_type).collect();
            format!("({})", e_strs.join(", "))
        }
        Type::Array(elem, len, _) => format!("[{}; {}]", format_ast_type(elem), len),
        Type::DynTrait(inner, _) => format!("dyn {}", format_ast_type(inner)),
    }
}

fn format_fn_signature(
    name: &str,
    generic_params: &Option<Vec<GenericParam>>,
    params: &[(pace_ast::Ident, Type)],
    return_type: &Option<Type>,
    is_static: bool,
    is_async: bool,
    is_extern: bool,
) -> String {
    let mut prefix = String::new();
    if is_extern {
        prefix.push_str("extern ");
    }
    if is_static {
        prefix.push_str("static ");
    }
    if is_async {
        prefix.push_str("async ");
    }
    let p_strs: Vec<String> = params
        .iter()
        .map(|(p, t)| format!("{}: {}", p.name, format_ast_type(t)))
        .collect();
    let ret = match return_type {
        Some(t) => format!(" -> {}", format_ast_type(t)),
        None => String::new(),
    };
    format!(
        "{}fn {}{}({}){}",
        prefix,
        name,
        format_generics(generic_params),
        p_strs.join(", "),
        ret
    )
}

fn line_number_for(source: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(source.len());
    source[..clamped].bytes().filter(|&b| b == b'\n').count() + 1
}

fn collect_field_members(
    fields: &[FieldDef],
    static_fields: &[StaticFieldDef],
    source: &str,
    comments: &[(Span, String)],
    file_id: FileId,
    members: &mut Vec<DocMember>,
) {
    for f in fields {
        if f.is_private {
            continue;
        }
        let kw = if f.is_mut { "var" } else { "let" };
        members.push(DocMember {
            kind: "field".to_string(),
            name: f.name.name.to_string(),
            signature: format!("{} {}: {}", kw, f.name.name, format_ast_type(&f.ty)),
            doc: extract_doc_comment(source, comments, file_id, f.name.span.start as usize),
        });
    }
    for sf in static_fields {
        if sf.is_private {
            continue;
        }
        members.push(DocMember {
            kind: "static_field".to_string(),
            name: sf.name.name.to_string(),
            signature: format!("static let {}: {}", sf.name.name, format_ast_type(&sf.ty)),
            doc: extract_doc_comment(source, comments, file_id, sf.name.span.start as usize),
        });
    }
}

fn collect_method_members(
    methods: &[Decl],
    source: &str,
    comments: &[(Span, String)],
    file_id: FileId,
    members: &mut Vec<DocMember>,
) {
    for m in methods {
        if let Decl::Function {
            name,
            generic_params,
            params,
            return_type,
            is_static,
            is_private,
            is_async,
            is_extern,
            span,
            ..
        } = m
        {
            if *is_private {
                continue;
            }
            members.push(DocMember {
                kind: "method".to_string(),
                name: name.name.to_string(),
                signature: format_fn_signature(
                    name.name.as_str(),
                    generic_params,
                    params,
                    return_type,
                    *is_static,
                    *is_async,
                    *is_extern,
                ),
                doc: extract_doc_comment(source, comments, file_id, span.start as usize),
            });
        }
    }
}

/// Generates static documentation for all public declarations in a Pace workspace.
pub fn generate_docs(
    entry_file: &Path,
    package_name: &str,
    dependencies: &HashMap<String, PathBuf>,
    workspace_root: Option<&Path>,
) -> Result<DocPackage, String> {
    let empty_overrides = HashMap::new();
    let (program, source_map, diags) =
        crate::analyze_workspace(entry_file, &empty_overrides, dependencies)?;

    if !diags.is_empty() {
        let mut reporter = pace_errors::Reporter::new();
        for d in diags {
            reporter.report(d);
        }
        reporter.emit_all(&source_map);
        return Err("Documentation generation failed due to syntax errors".to_string());
    }

    let canon_root = workspace_root.and_then(|r| r.canonicalize().ok());
    let mut items = Vec::new();

    for mod_name in &program.module_order {
        let Some(module) = program.modules.get(mod_name) else {
            continue;
        };
        let Some((file_path, source)) = source_map.get_file(module.file_id) else {
            continue;
        };
        if file_path.starts_with("__pace_std__/") {
            continue;
        }
        if let Some(root) = &canon_root
            && let Ok(canon_file) = Path::new(file_path).canonicalize()
            && !canon_file.starts_with(root)
        {
            continue;
        }

        let rel_file = if let Some(root) = workspace_root {
            Path::new(file_path)
                .strip_prefix(root)
                .unwrap_or(Path::new(file_path))
                .to_string_lossy()
                .to_string()
        } else {
            Path::new(file_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| file_path.clone())
        };

        for decl in &module.declarations {
            let span = decl.span();
            let line = line_number_for(source, span.start as usize);
            let doc = extract_doc_comment(
                source,
                &module.comments,
                module.file_id,
                span.start as usize,
            );
            let (annotations, deprecated) = extract_decl_annotations(decl);
            let module_str = mod_name.as_str().to_string();

            match decl {
                Decl::Function {
                    name,
                    generic_params,
                    params,
                    return_type,
                    is_static,
                    is_private,
                    is_async,
                    is_extern,
                    ..
                } if !*is_private => {
                    items.push(DocItem {
                        kind: "function".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: format_fn_signature(
                            name.name.as_str(),
                            generic_params,
                            params,
                            return_type,
                            *is_static,
                            *is_async,
                            *is_extern,
                        ),
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members: Vec::new(),
                    });
                }
                Decl::Class {
                    name,
                    generic_params,
                    with,
                    fields,
                    static_fields,
                    methods,
                    is_private,
                    ..
                } if !*is_private => {
                    let mut sig = format!("class {}{}", name.name, format_generics(generic_params));
                    if !with.is_empty() {
                        let traits: Vec<String> = with.iter().map(|t| t.name.to_string()).collect();
                        sig.push_str(&format!(" with {}", traits.join(", ")));
                    }
                    let mut members = Vec::new();
                    collect_field_members(
                        fields,
                        static_fields,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    collect_method_members(
                        methods,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    items.push(DocItem {
                        kind: "class".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::Struct {
                    name,
                    generic_params,
                    with,
                    fields,
                    static_fields,
                    methods,
                    is_private,
                    ..
                } if !*is_private => {
                    let mut sig =
                        format!("struct {}{}", name.name, format_generics(generic_params));
                    if !with.is_empty() {
                        let traits: Vec<String> = with.iter().map(|t| t.name.to_string()).collect();
                        sig.push_str(&format!(" with {}", traits.join(", ")));
                    }
                    let mut members = Vec::new();
                    collect_field_members(
                        fields,
                        static_fields,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    collect_method_members(
                        methods,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    items.push(DocItem {
                        kind: "struct".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::Actor {
                    name,
                    generic_params,
                    with,
                    fields,
                    methods,
                    is_private,
                    ..
                } if !*is_private => {
                    let mut sig = format!("actor {}{}", name.name, format_generics(generic_params));
                    if !with.is_empty() {
                        let traits: Vec<String> = with.iter().map(|t| t.name.to_string()).collect();
                        sig.push_str(&format!(" with {}", traits.join(", ")));
                    }
                    let mut members = Vec::new();
                    collect_field_members(
                        fields,
                        &[],
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    collect_method_members(
                        methods,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    items.push(DocItem {
                        kind: "actor".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::Trait {
                    name,
                    generic_params,
                    methods,
                    is_private,
                    ..
                } if !*is_private => {
                    let sig = format!("trait {}{}", name.name, format_generics(generic_params));
                    let mut members = Vec::new();
                    collect_method_members(
                        methods,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    items.push(DocItem {
                        kind: "trait".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::Extension {
                    name,
                    generic_params,
                    target_type,
                    with,
                    methods,
                    is_private,
                    ..
                } if !*is_private => {
                    let ext_label = name
                        .as_ref()
                        .map(|n| n.name.to_string())
                        .unwrap_or_else(|| "extension".to_string());
                    let with_clause = if with.is_empty() {
                        String::new()
                    } else {
                        let names: Vec<_> = with.iter().map(|w| w.name.as_str()).collect();
                        format!(" with {}", names.join(", "))
                    };
                    let sig = format!(
                        "extension {}{} on {}{}",
                        name.as_ref().map(|n| n.name.as_str()).unwrap_or(""),
                        format_generics(generic_params),
                        format_ast_type(target_type),
                        with_clause
                    );
                    let mut members = Vec::new();
                    collect_method_members(
                        methods,
                        source,
                        &module.comments,
                        module.file_id,
                        &mut members,
                    );
                    items.push(DocItem {
                        kind: "extension".to_string(),
                        name: ext_label,
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::Enum {
                    name,
                    generic_params,
                    variants,
                    is_private,
                    ..
                } if !*is_private => {
                    let sig = format!("enum {}{}", name.name, format_generics(generic_params));
                    let members = variants
                        .iter()
                        .map(
                            |EnumVariant {
                                 name: vname,
                                 fields,
                                 span: vspan,
                                 ..
                             }| {
                                let vsig = match fields {
                                    Some(fs) if !fs.is_empty() => {
                                        let args: Vec<String> = fs
                                            .iter()
                                            .map(|(n, t)| {
                                                format!("{}: {}", n.name, format_ast_type(t))
                                            })
                                            .collect();
                                        format!("{}({})", vname.name, args.join(", "))
                                    }
                                    _ => vname.name.to_string(),
                                };
                                DocMember {
                                    kind: "variant".to_string(),
                                    name: vname.name.to_string(),
                                    signature: vsig,
                                    doc: extract_doc_comment(
                                        source,
                                        &module.comments,
                                        module.file_id,
                                        vspan.start as usize,
                                    ),
                                }
                            },
                        )
                        .collect();
                    items.push(DocItem {
                        kind: "enum".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: sig,
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members,
                    });
                }
                Decl::TypeAlias {
                    name,
                    generic_params,
                    ty,
                    is_private,
                    ..
                } if !*is_private => {
                    items.push(DocItem {
                        kind: "type".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: format!(
                            "type {}{} = {}",
                            name.name,
                            format_generics(generic_params),
                            format_ast_type(ty)
                        ),
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members: Vec::new(),
                    });
                }
                Decl::Let {
                    name,
                    ty,
                    is_private,
                    ..
                }
                | Decl::Var {
                    name,
                    ty,
                    is_private,
                    ..
                } if !*is_private => {
                    let kw = if matches!(decl, Decl::Var { .. }) {
                        "var"
                    } else {
                        "let"
                    };
                    let ty_str = ty
                        .as_ref()
                        .map(|t| format!(": {}", format_ast_type(t)))
                        .unwrap_or_default();
                    items.push(DocItem {
                        kind: "value".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: format!("{} {}{}", kw, name.name, ty_str),
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members: Vec::new(),
                    });
                }
                Decl::Const {
                    name,
                    ty,
                    is_private,
                    ..
                } if !*is_private => {
                    let ty_str = ty
                        .as_ref()
                        .map(|t| format!(": {}", format_ast_type(t)))
                        .unwrap_or_default();
                    items.push(DocItem {
                        kind: "const".to_string(),
                        name: name.name.to_string(),
                        module: module_str,
                        signature: format!("const {}{}", name.name, ty_str),
                        doc,
                        file: rel_file.clone(),
                        line,
                        annotations,
                        deprecated,
                        members: Vec::new(),
                    });
                }
                _ => {}
            }
        }
    }

    Ok(DocPackage {
        name: package_name.to_string(),
        version: None,
        dependencies: BTreeMap::new(),
        items,
    })
}

fn extract_decl_annotations(decl: &Decl) -> (Vec<String>, Option<String>) {
    let annots: &[pace_ast::Annotation] = match decl {
        Decl::Function { annotations, .. }
        | Decl::Class { annotations, .. }
        | Decl::Struct { annotations, .. }
        | Decl::Actor { annotations, .. }
        | Decl::Trait { annotations, .. }
        | Decl::Extension { annotations, .. }
        | Decl::Enum { annotations, .. }
        | Decl::TypeAlias { annotations, .. } => annotations,
        _ => &[],
    };
    let mut names = Vec::with_capacity(annots.len());
    let mut deprecated = None;
    for a in annots {
        let aname = a.name.name.as_str();
        names.push(format!("@{}", aname));
        if aname == "deprecated" {
            let msg = a
                .args
                .as_ref()
                .and_then(|args| args.first())
                .and_then(|arg| match &arg.expr {
                    pace_ast::Expr::StringLiteral(s, _) => Some(s.trim_matches('"').to_string()),
                    _ => None,
                })
                .unwrap_or_else(|| "deprecated".to_string());
            deprecated = Some(msg);
        }
    }
    (names, deprecated)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocExample {
    pub item_name: String,
    pub file: String,
    pub line: usize,
    pub code: String,
}

pub fn extract_doc_examples(pkg: &DocPackage) -> Vec<DocExample> {
    fn collect_from_doc(
        item_name: &str,
        file: &str,
        line: usize,
        doc: Option<&str>,
        pkg_name: &str,
        out: &mut Vec<DocExample>,
    ) {
        let Some(doc_str) = doc else {
            return;
        };
        let mut in_block = false;
        let mut include_block = false;
        let mut block_lines: Vec<String> = Vec::new();
        for raw_line in doc_str.lines() {
            let trimmed = raw_line.trim();
            if !in_block {
                if let Some(lang) = trimmed.strip_prefix("```") {
                    let tokens: Vec<&str> = lang
                        .split([',', ' ', '\t'])
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .collect();
                    let is_pace = tokens.is_empty() || tokens.first() == Some(&"pace");
                    let is_ignored = tokens.contains(&"ignore");
                    in_block = true;
                    include_block = is_pace && !is_ignored;
                    block_lines.clear();
                }
            } else if trimmed.starts_with("```") {
                if include_block && !block_lines.is_empty() {
                    let code = wrap_doc_example(&block_lines, pkg_name);
                    out.push(DocExample {
                        item_name: item_name.to_string(),
                        file: file.to_string(),
                        line,
                        code,
                    });
                }
                in_block = false;
                include_block = false;
                block_lines.clear();
            } else if include_block {
                block_lines.push(raw_line.to_string());
            }
        }
    }

    fn wrap_doc_example(lines: &[String], pkg_name: &str) -> String {
        let full = lines.join("\n");
        if full.contains("fn main(") || full.contains("async fn main(") {
            return full;
        }
        let mut imports = Vec::new();
        let mut body = Vec::new();
        let mut has_pkg_import = false;
        for line in lines {
            if line.trim_start().starts_with("import ") {
                if line.contains(pkg_name) {
                    has_pkg_import = true;
                }
                imports.push(line.clone());
            } else {
                body.push(format!("    {}", line));
            }
        }
        if !has_pkg_import && !pkg_name.is_empty() && pkg_name != "main" && pkg_name != "module" {
            imports.insert(0, format!("import {}", pkg_name));
        }
        let mut out = imports.join("\n");
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str("fn main() {\n");
        out.push_str(&body.join("\n"));
        out.push_str("\n}\n");
        out
    }

    let mut examples = Vec::new();
    for item in &pkg.items {
        collect_from_doc(
            &item.name,
            &item.file,
            item.line,
            item.doc.as_deref(),
            &pkg.name,
            &mut examples,
        );
        for member in &item.members {
            let full_name = format!("{}.{}", item.name, member.name);
            collect_from_doc(
                &full_name,
                &item.file,
                item.line,
                member.doc.as_deref(),
                &pkg.name,
                &mut examples,
            );
        }
    }
    examples
}

pub fn render_docs_json(pkg: &DocPackage) -> Result<String, String> {
    serde_json::to_string_pretty(pkg).map_err(|e| format!("Failed to serialize docs JSON: {}", e))
}

pub fn render_docs_markdown(pkg: &DocPackage) -> String {
    let mut out = format!("# {} Documentation\n\n", pkg.name);
    if pkg.items.is_empty() {
        out.push_str("_No public declarations found._\n");
        return out;
    }
    for item in &pkg.items {
        out.push_str(&format!("## `{}` ({})\n\n", item.name, item.kind));
        out.push_str(&format!("```pace\n{}\n```\n\n", item.signature));
        if let Some(doc) = &item.doc {
            out.push_str(doc);
            out.push_str("\n\n");
        }
        if !item.members.is_empty() {
            for m in &item.members {
                out.push_str(&format!("- `{}`", m.signature));
                if let Some(mdoc) = &m.doc {
                    out.push_str(&format!(" — {}", mdoc.replace('\n', " ")));
                }
                out.push('\n');
            }
            out.push('\n');
        }
        out.push_str(&format!(
            "_Defined at `{}:{}`_\n\n---\n\n",
            item.file, item.line
        ));
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_docs_html(pkg: &DocPackage) -> String {
    let mut nav = String::new();
    let mut body = String::new();
    for item in &pkg.items {
        let anchor = format!("{}-{}", item.kind, item.name);
        nav.push_str(&format!(
            "<li><a href=\"#{}\"><span class=\"badge\">{}</span> {}</a></li>\n",
            escape_html(&anchor),
            escape_html(&item.kind),
            escape_html(&item.name)
        ));
        body.push_str(&format!(
            "<section class=\"item\" id=\"{}\" data-name=\"{}\">\n",
            escape_html(&anchor),
            escape_html(&item.name.to_lowercase())
        ));
        body.push_str(&format!(
            "<h2><span class=\"badge\">{}</span> {}</h2>\n<pre><code>{}</code></pre>\n",
            escape_html(&item.kind),
            escape_html(&item.name),
            escape_html(&item.signature)
        ));
        if let Some(doc) = &item.doc {
            body.push_str(&format!(
                "<p class=\"doc\">{}</p>\n",
                escape_html(doc).replace('\n', "<br/>")
            ));
        }
        if !item.members.is_empty() {
            body.push_str("<ul class=\"members\">\n");
            for m in &item.members {
                body.push_str(&format!(
                    "<li><code>{}</code>{}</li>\n",
                    escape_html(&m.signature),
                    m.doc
                        .as_ref()
                        .map(|d| format!(" — <span class=\"mdoc\">{}</span>", escape_html(d)))
                        .unwrap_or_default()
                ));
            }
            body.push_str("</ul>\n");
        }
        body.push_str(&format!(
            "<div class=\"loc\">{}:{}</div>\n</section>\n",
            escape_html(&item.file),
            item.line
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<title>{title} — Pace Docs</title>
<style>
body {{ font-family: system-ui, -apple-system, sans-serif; margin: 0; display: flex; min-height: 100vh; color: #1f2328; background: #ffffff; }}
aside {{ width: 260px; border-right: 1px solid #d0d7de; padding: 16px; background: #f6f8fa; position: sticky; top: 0; height: 100vh; overflow-y: auto; box-sizing: border-box; }}
aside h1 {{ font-size: 16px; margin: 0 0 12px; }}
aside input {{ width: 100%; padding: 6px 8px; margin-bottom: 12px; border: 1px solid #d0d7de; border-radius: 6px; box-sizing: border-box; }}
aside ul {{ list-style: none; padding: 0; margin: 0; }}
aside li {{ margin: 4px 0; }}
aside a {{ text-decoration: none; color: #0969da; font-size: 14px; }}
main {{ flex: 1; padding: 28px 40px; max-width: 900px; }}
.item {{ border-bottom: 1px solid #eaeef2; padding: 18px 0; }}
.badge {{ display: inline-block; font-size: 11px; padding: 2px 6px; border-radius: 4px; background: #ddf4ff; color: #0969da; margin-right: 6px; vertical-align: middle; }}
pre {{ background: #f6f8fa; padding: 12px; border-radius: 6px; overflow-x: auto; }}
.doc {{ line-height: 1.5; }}
.members li {{ margin: 6px 0; }}
.loc {{ font-size: 12px; color: #57606a; margin-top: 8px; }}
</style>
</head>
<body>
<aside>
<h1>{title}</h1>
<input id="filter" type="search" placeholder="Filter symbols..." oninput="filterDocs(this.value)"/>
<ul>{nav}</ul>
</aside>
<main>{body}</main>
<script>
function filterDocs(q) {{
  q = q.toLowerCase();
  document.querySelectorAll('.item').forEach(el => {{
    el.style.display = el.dataset.name.includes(q) ? '' : 'none';
  }});
}}
</script>
</body>
</html>
"#,
        title = escape_html(&pkg.name),
        nav = nav,
        body = body
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_doc_comment_handles_multiline_annotations_and_blank_lines() {
        let src = r#"/// File header

/// Adds two numbers.
/// Returns their sum.
@inline
fn add(a: int, b: int) -> int => a + b
"#;
        let lexer = pace_lexer::Lexer::new(src, FileId(0));
        let mut parser = pace_parser::Parser::new(lexer);
        let (decls, parse_diags, comments) = parser.parse_program();
        assert!(parse_diags.is_empty());
        assert_eq!(decls.len(), 1);
        let doc = extract_doc_comment(src, &comments, FileId(0), decls[0].span().start as usize);
        assert_eq!(
            doc.as_deref(),
            Some("Adds two numbers.\nReturns their sum.")
        );
    }

    #[test]
    fn test_extract_decl_annotations_and_deprecated_json() {
        let src = r#"@deprecated("Use add2 instead")
@inline
fn add(a: int, b: int) -> int => a + b
"#;
        let lexer = pace_lexer::Lexer::new(src, FileId(0));
        let mut parser = pace_parser::Parser::new(lexer);
        let (decls, parse_diags, _) = parser.parse_program();
        assert!(parse_diags.is_empty());
        let (annots, deprecated) = extract_decl_annotations(&decls[0]);
        assert_eq!(
            annots,
            vec!["@deprecated".to_string(), "@inline".to_string()]
        );
        assert_eq!(deprecated.as_deref(), Some("Use add2 instead"));

        let pkg = DocPackage {
            name: "demo".to_string(),
            version: Some("0.1.0".to_string()),
            dependencies: BTreeMap::from([("http".to_string(), "^1.0.0".to_string())]),
            items: vec![DocItem {
                kind: "function".to_string(),
                name: "add".to_string(),
                module: "main".to_string(),
                signature: "fn add(a: int, b: int) -> int".to_string(),
                doc: None,
                file: "src/main.pace".to_string(),
                line: 3,
                annotations: annots,
                deprecated,
                members: Vec::new(),
            }],
        };
        let json = render_docs_json(&pkg).unwrap();
        assert!(json.contains("\"version\": \"0.1.0\""));
        assert!(json.contains("\"http\": \"^1.0.0\""));
        assert!(json.contains("\"module\": \"main\""));
        assert!(json.contains("\"deprecated\": \"Use add2 instead\""));

        let pkg_with_doc = DocPackage {
            name: "math_pkg".to_string(),
            version: None,
            dependencies: BTreeMap::new(),
            items: vec![DocItem {
                kind: "function".to_string(),
                name: "add".to_string(),
                module: "lib".to_string(),
                signature: "fn add(a: int, b: int) -> int".to_string(),
                doc: Some(
                    "Adds two numbers.\n```pace\nlet s = add(1, 2)\nassert(s == 3)\n```"
                        .to_string(),
                ),
                file: "src/lib.pace".to_string(),
                line: 1,
                annotations: Vec::new(),
                deprecated: None,
                members: Vec::new(),
            }],
        };
        let examples = extract_doc_examples(&pkg_with_doc);
        assert_eq!(examples.len(), 1);
        assert!(examples[0].code.contains("import math_pkg"));
        assert!(examples[0].code.contains("fn main()"));
        assert!(examples[0].code.contains("let s = add(1, 2)"));

        let pkg_with_ignored = DocPackage {
            name: "math_pkg".to_string(),
            version: None,
            dependencies: BTreeMap::new(),
            items: vec![DocItem {
                kind: "function".to_string(),
                name: "sub".to_string(),
                module: "lib".to_string(),
                signature: "fn sub(a: int, b: int) -> int".to_string(),
                doc: Some("```pace,ignore\nsub(1, 2)\n```".to_string()),
                file: "src/lib.pace".to_string(),
                line: 10,
                annotations: Vec::new(),
                deprecated: None,
                members: Vec::new(),
            }],
        };
        assert!(extract_doc_examples(&pkg_with_ignored).is_empty());
    }
}
