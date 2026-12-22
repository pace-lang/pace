use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;

use crate::Backend;
use crate::find_node;

fn markdown_hover(content: String) -> Hover {
    markdown_hover_with_range(content, None)
}

fn markdown_hover_with_range(content: String, range: Option<Range>) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: content,
        }),
        range,
    }
}

fn span_to_lsp_range(text: &str, span: pace_span::Span) -> Range {
    Range {
        start: crate::diagnostics::offset_to_position(text, span.start as usize),
        end: crate::diagnostics::offset_to_position(text, span.end as usize),
    }
}

fn span_contains(span: pace_span::Span, file_id: pace_span::FileId, offset: usize) -> bool {
    span.file_id == file_id && offset >= span.start as usize && offset <= span.end as usize
}

fn ident_word_at(text: &str, offset: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = offset.min(bytes.len());
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    let mut end = offset.min(bytes.len());
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if start < end {
        text.get(start..end)
    } else {
        None
    }
}

fn keyword_hover_at(text: &str, offset: usize) -> Option<&'static str> {
    let word = ident_word_at(text, offset)?;
    match word {
        "var" => Some("```pace\nvar name: T = value\n```\n\nDeclares a mutable variable or field."),
        "let" => Some("```pace\nlet name: T = value\n```\n\nDeclares an immutable binding."),
        "fn" => Some(
            "```pace\nfn name(params) -> ReturnType { ... }\n```\n\nDeclares a function or method.",
        ),
        "enum" => Some(
            "```pace\nenum Name { Variant, ... }\n```\n\nDeclares an algebraic sum type (tagged union) with optional associated values and methods.",
        ),
        "import" => Some(
            "```pace\nimport module.path\n```\n\nImports public symbols from another module or package.",
        ),
        "pub" => Some("`pub` — Marks a declaration or member as visible outside its module."),
        "priv" => Some("`priv` — Restricts a struct/class/actor member to the declaring type."),
        "self" => Some("`self` — Reference to the current receiver instance inside a method."),
        "return" => {
            Some("```pace\nreturn expr\n```\n\nReturns from the enclosing function or method.")
        }
        "match" => Some(
            "```pace\nmatch value { pattern => expr, ... }\n```\n\nExhaustive pattern matching expression/statement.",
        ),
        "if" => Some(
            "```pace\nif cond { ... } else { ... }\n```\n\nConditional branch (can also be used as an expression).",
        ),
        "else" => Some("`else` — Fallback branch for an `if` expression/statement."),
        "while" => {
            Some("```pace\nwhile cond { ... }\n```\n\nLoops while `cond` evaluates to `true`.")
        }
        "for" => Some(
            "```pace\nfor item in iterable { ... }\n```\n\nIterates over elements of a collection or range.",
        ),
        "in" => Some("`in` — Separates the loop binding from the iterable in a `for` loop."),
        "break" => Some("`break` — Exits the innermost `while` or `for` loop."),
        "continue" => Some("`continue` — Skips to the next iteration of the innermost loop."),
        "true" | "false" => Some("`bool` literal (`true` or `false`)."),
        "null" => Some("`null` — Empty value for an optional type `T?`."),
        "int" => Some("```pace\nint\n```\n\n64-bit signed integer primitive."),
        "float" => Some("```pace\nfloat\n```\n\n64-bit IEEE-754 floating-point primitive."),
        "bool" => Some("```pace\nbool\n```\n\nBoolean primitive (`true` or `false`)."),
        "string" => Some("```pace\nstring\n```\n\nUTF-8 immutable string primitive."),
        "Unit" => Some(
            "```pace\nUnit\n```\n\nUnit type (single value `()`, used as the return type for procedures).",
        ),
        "defer" => Some(
            "```pace\ndefer { ... }\n```\n\nRuns cleanup statements in LIFO order when execution leaves the enclosing lexical block (on fall-through, `return`, `break`, or `continue`).",
        ),
        "Weak" => Some(
            "```pace\nWeak<T>\n```\n\nNon-owning weak reference to a reference-counted type `T` for breaking retain cycles. Construct with `Weak(obj)` and call `.upgrade()` to get `T?` (`null` if deallocated).",
        ),
        "actor" => Some(
            "```pace\nactor Name { ... }\n```\n\nIsolated concurrent reference type whose methods execute sequentially via a serialized mailbox. Parameters and return values must be `Sendable`.",
        ),
        "class" => Some(
            "```pace\nclass Name { ... }\n```\n\nSingle-thread shared reference type managed by deterministic ARC with optional `fn deinit()`.",
        ),
        "struct" => Some(
            "```pace\nstruct Name { ... }\n```\n\nValue type stored inline/on the stack with copy semantics and zero ARC cycle risk.",
        ),
        "trait" => Some(
            "```pace\ntrait Name { ... }\n```\n\nBehavioral contract implemented by `struct`, `class`, `actor`, or `enum` via `with Name` (or `dyn Name` for dynamic dispatch).",
        ),
        "dyn" => Some(
            "```pace\ndyn Trait\n```\n\nFat-pointer dynamic dispatch handle for any type implementing `Trait`.",
        ),
        "async" => Some(
            "```pace\nasync fn name(...) -> Future<T>\n```\n\nDeclares a suspending function backed by a lazy 64 KB stackful cooperative fiber.",
        ),
        "await" => Some(
            "```pace\nawait future\n```\n\nSuspends the current fiber until a `Future<T>` completes and returns `T`.",
        ),
        "unsafe" => Some(
            "```pace\nunsafe { ... }\n```\n\nMarks a block or function permitted to perform raw `Ptr` dereferences or unchecked FFI operations.",
        ),
        "extern" => Some(
            "```pace\nextern fn name(...) -> Ret\n```\n\nDeclares a foreign C ABI function (often paired with `@link(...)`).",
        ),
        "Result" => Some(
            "```pace\nResult<T, E>\n```\n\nExplicit success (`ok(v)`) or error (`error(e)`) value. Propagate with `?` or handle with `catch` / `match`.",
        ),
        "Future" => Some(
            "```pace\nFuture<T>\n```\n\nARC-managed handle to an asynchronous fiber or actor call. Unwrap with `await`.",
        ),
        _ => None,
    }
}

fn enrich_builtin_hover(hover_text: &str) -> (String, Option<&'static str>) {
    if let Some(rest) = hover_text.strip_prefix("fn string.")
        && let Some((sig, doc)) = match rest {
            "split(string) -> List<string>" => Some((
                "fn string.split(separator: string) -> List<string>",
                "Splits the string into substrings separated by `separator`.",
            )),
            "contains(string) -> bool" => Some((
                "fn string.contains(substr: string) -> bool",
                "Returns `true` if the string contains `substr`.",
            )),
            "startsWith(string) -> bool" => Some((
                "fn string.startsWith(prefix: string) -> bool",
                "Returns `true` if the string starts with `prefix`.",
            )),
            "endsWith(string) -> bool" => Some((
                "fn string.endsWith(suffix: string) -> bool",
                "Returns `true` if the string ends with `suffix`.",
            )),
            "indexOf(string) -> int" => Some((
                "fn string.indexOf(substr: string) -> int",
                "Returns the byte index of the first occurrence of `substr`, or `-1` if not found.",
            )),
            "indexOfFrom(string, int) -> int" => Some((
                "fn string.indexOfFrom(substr: string, start: int) -> int",
                "Returns the byte index of `substr` starting at `start`, or `-1` if not found.",
            )),
            "replace(string, string) -> string" => Some((
                "fn string.replace(from: string, to: string) -> string",
                "Replaces all occurrences of `from` with `to`.",
            )),
            "slice(int, int) -> string" => Some((
                "fn string.slice(start: int, end: int) -> string",
                "Returns the substring in `[start, end)`.",
            )),
            "sliceBytes(int, int) -> string" => Some((
                "fn string.sliceBytes(start: int, end: int) -> string",
                "Returns the substring for byte range `[start, end)`.",
            )),
            "trim() -> string" => Some((
                "fn string.trim() -> string",
                "Removes leading and trailing ASCII whitespace.",
            )),
            "trimStart() -> string" => Some((
                "fn string.trimStart() -> string",
                "Removes leading ASCII whitespace.",
            )),
            "trimEnd() -> string" => Some((
                "fn string.trimEnd() -> string",
                "Removes trailing ASCII whitespace.",
            )),
            "toLower() -> string" => Some((
                "fn string.toLower() -> string",
                "Returns a lowercase copy of the string.",
            )),
            "toUpper() -> string" => Some((
                "fn string.toUpper() -> string",
                "Returns an uppercase copy of the string.",
            )),
            "lines() -> List<string>" => Some((
                "fn string.lines() -> List<string>",
                "Splits the string into lines.",
            )),
            "chars() -> List<string>" => Some((
                "fn string.chars() -> List<string>",
                "Returns a list of single-character strings.",
            )),
            "bytes() -> List<int>" => Some((
                "fn string.bytes() -> List<int>",
                "Returns the UTF-8 bytes of the string as integers.",
            )),
            "toInt() -> Result<int, string>" => Some((
                "fn string.toInt() -> Result<int, string>",
                "Parses the string as a base-10 integer.",
            )),
            "toFloat() -> Result<float, string>" => Some((
                "fn string.toFloat() -> Result<float, string>",
                "Parses the string as a floating-point number.",
            )),
            "charAt(int) -> string?" => Some((
                "fn string.charAt(index: int) -> string?",
                "Returns the character at `index`, or `null` if out of bounds.",
            )),
            "byteAt(int) -> int" => Some((
                "fn string.byteAt(index: int) -> int",
                "Returns the byte value at `index`.",
            )),
            "repeat(int) -> string" => Some((
                "fn string.repeat(count: int) -> string",
                "Repeats the string `count` times.",
            )),
            "padStart(int, string) -> string" => Some((
                "fn string.padStart(targetLen: int, pad: string) -> string",
                "Pads the start of the string until it reaches `targetLen`.",
            )),
            "padEnd(int, string) -> string" => Some((
                "fn string.padEnd(targetLen: int, pad: string) -> string",
                "Pads the end of the string until it reaches `targetLen`.",
            )),
            _ => None,
        }
    {
        return (sig.to_string(), Some(doc));
    }
    if hover_text.starts_with("(field) string.len:") {
        return (
            hover_text.to_string(),
            Some("Number of UTF-8 characters in the string."),
        );
    }
    if hover_text.starts_with("(field) string.byteLen:") {
        return (
            hover_text.to_string(),
            Some("Length of the string in UTF-8 bytes."),
        );
    }
    if hover_text.starts_with("(field) List<") && hover_text.contains(".len:") {
        return (
            hover_text.to_string(),
            Some("Number of elements in the list."),
        );
    }
    if hover_text.starts_with("fn List<") {
        if hover_text.contains(".push(") {
            return (
                hover_text.to_string(),
                Some("Appends an element to the end of the list."),
            );
        }
        if hover_text.contains(".pop(") {
            return (
                hover_text.to_string(),
                Some("Removes and returns the last element, or `null` if empty."),
            );
        }
        if hover_text.contains(".join(") {
            return (
                hover_text.to_string(),
                Some("Joins list elements into a string using the given separator."),
            );
        }
    }
    if hover_text.starts_with("fn Weak<") && hover_text.contains(".upgrade(") {
        return (
            hover_text.to_string(),
            Some("Attempts to upgrade to a strong reference, returning `null` if deallocated."),
        );
    }
    (hover_text.to_string(), None)
}

pub(crate) fn extract_doc_above_offset(src: &str, byte_offset: usize) -> Option<String> {
    let prefix = src.get(..byte_offset.min(src.len()))?;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let before = &src[..line_start];
    let mut doc_lines = Vec::new();
    for line in before.lines().rev() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("///") {
            doc_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        } else if trimmed.starts_with('@') || trimmed.is_empty() {
            if !doc_lines.is_empty() && trimmed.is_empty() {
                break;
            }
        } else {
            break;
        }
    }
    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n"))
    }
}

fn find_def_doc_at(
    tc: &pace_ty::TypeChecker,
    source_map: &pace_span::SourceMap,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<String> {
    let mut best_def: Option<pace_span::Span> = None;
    let mut best_len = usize::MAX;
    for (usage_span, def_span) in &tc.definition_info {
        if span_contains(*usage_span, file_id, offset) {
            let len = usage_span.end.saturating_sub(usage_span.start) as usize;
            if len < best_len {
                best_len = len;
                best_def = Some(*def_span);
            }
        }
    }
    let def_span = best_def?;
    let target_src = source_map.get_source(def_span.file_id)?;
    extract_doc_above_offset(target_src, def_span.start as usize)
}

pub(crate) fn doc_for_span(
    source_map: &pace_span::SourceMap,
    span: pace_span::Span,
) -> Option<Documentation> {
    let src = source_map.get_source(span.file_id)?;
    let doc = extract_doc_above_offset(src, span.start as usize)?;
    Some(Documentation::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value: doc,
    }))
}

fn find_decl_span_by_name(hir: &pace_hir::Program, mangled_name: &str) -> Option<pace_span::Span> {
    for module in hir.modules.values() {
        for decl in &module.declarations {
            match decl {
                pace_hir::Decl::Function { name, span, .. }
                | pace_hir::Decl::Class { name, span, .. }
                | pace_hir::Decl::Struct { name, span, .. }
                | pace_hir::Decl::Actor { name, span, .. }
                | pace_hir::Decl::Enum { name, span, .. }
                | pace_hir::Decl::Trait { name, span, .. }
                    if name.as_str() == mangled_name =>
                {
                    return Some(*span);
                }
                pace_hir::Decl::Class { methods, .. }
                | pace_hir::Decl::Struct { methods, .. }
                | pace_hir::Decl::Actor { methods, .. }
                | pace_hir::Decl::Trait { methods, .. } => {
                    for m in methods {
                        if let pace_hir::Decl::Function { name, span, .. } = m
                            && name.as_str() == mangled_name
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

fn find_ast_doc_for_name(
    ast: &pace_ast::Program,
    source_map: &pace_span::SourceMap,
    name: &str,
) -> Option<String> {
    for module in ast.modules.values() {
        let Some(src) = source_map.get_source(module.file_id) else {
            continue;
        };
        for decl in &module.declarations {
            let (decl_name, decl_span) = match decl {
                pace_ast::Decl::Function { name, span, .. }
                | pace_ast::Decl::Class { name, span, .. }
                | pace_ast::Decl::Struct { name, span, .. }
                | pace_ast::Decl::Actor { name, span, .. }
                | pace_ast::Decl::Trait { name, span, .. }
                | pace_ast::Decl::Enum { name, span, .. }
                | pace_ast::Decl::TypeAlias { name, span, .. }
                | pace_ast::Decl::Let { name, span, .. }
                | pace_ast::Decl::Var { name, span, .. }
                | pace_ast::Decl::Const { name, span, .. } => (name.name.as_str(), *span),
                _ => continue,
            };
            if decl_name == name {
                return pace_driver::doc::extract_doc_comment(
                    src,
                    &module.comments,
                    module.file_id,
                    decl_span.start as usize,
                );
            }
        }
    }
    None
}

fn format_ast_type(ty: &pace_ast::Type) -> String {
    match ty {
        pace_ast::Type::Named(id) => id.name.to_string(),
        pace_ast::Type::Generic(base, args, _) => {
            let arg_strs: Vec<String> = args.iter().map(format_ast_type).collect();
            format!("{}<{}>", format_ast_type(base), arg_strs.join(", "))
        }
        pace_ast::Type::Optional(inner, _) => format!("{}?", format_ast_type(inner)),
        pace_ast::Type::Closure(params, ret, _) => {
            let param_strs: Vec<String> = params.iter().map(format_ast_type).collect();
            format!("({}) -> {}", param_strs.join(", "), format_ast_type(ret))
        }
        pace_ast::Type::Tuple(elems, _) => {
            let elem_strs: Vec<String> = elems.iter().map(format_ast_type).collect();
            format!("({})", elem_strs.join(", "))
        }
        pace_ast::Type::Array(elem, len, _) => format!("[{}; {}]", format_ast_type(elem), len),
        pace_ast::Type::DynTrait(inner, _) => format!("dyn {}", format_ast_type(inner)),
    }
}

fn format_ast_fn_sig(
    prefix: Option<&str>,
    name: &str,
    params: &[(pace_ast::Ident, pace_ast::Type)],
    return_type: Option<&pace_ast::Type>,
) -> String {
    let param_strs: Vec<String> = params
        .iter()
        .map(|(p, t)| format!("{}: {}", p.name, format_ast_type(t)))
        .collect();
    let full_name = match prefix {
        Some(p) => format!("{}.{}", p, name),
        None => name.to_string(),
    };
    match return_type {
        Some(rt) => format!(
            "fn {}({}) -> {}",
            full_name,
            param_strs.join(", "),
            format_ast_type(rt)
        ),
        None => format!("fn {}({})", full_name, param_strs.join(", ")),
    }
}

fn find_decl_hover_at(
    ast: &pace_ast::Program,
    source_map: &pace_span::SourceMap,
    file_id: pace_span::FileId,
    offset: usize,
) -> Option<(String, pace_span::Span)> {
    for module in ast.modules.values() {
        if module.file_id != file_id {
            continue;
        }
        let src = source_map.get_source(file_id).unwrap_or_default();
        for decl in &module.declarations {
            match decl {
                pace_ast::Decl::Function {
                    name,
                    params,
                    return_type,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let sig = format_ast_fn_sig(None, &name.name, params, return_type.as_ref());
                        let mut out = format!("```pace\n{}\n```", sig);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some((out, name.span));
                    }
                    for (p, pty) in params {
                        if span_contains(p.span, file_id, offset) {
                            return Some((
                                format!(
                                    "```pace\n(parameter) {}: {}\n```",
                                    p.name,
                                    format_ast_type(pty)
                                ),
                                p.span,
                            ));
                        }
                    }
                }
                pace_ast::Decl::Class {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                }
                | pace_ast::Decl::Struct {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                }
                | pace_ast::Decl::Actor {
                    name,
                    fields,
                    methods,
                    span,
                    ..
                } => {
                    let kind_kw = match decl {
                        pace_ast::Decl::Class { .. } => "class",
                        pace_ast::Decl::Struct { .. } => "struct",
                        _ => "actor",
                    };
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\n{} {}\n```", kind_kw, name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some((out, name.span));
                    }
                    for f in fields {
                        if span_contains(f.name.span, file_id, offset) {
                            let doc = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                file_id,
                                f.name.span.start as usize,
                            );
                            let mut out = format!(
                                "```pace\n(field) {}.{}: {}\n```",
                                name.name,
                                f.name.name,
                                format_ast_type(&f.ty)
                            );
                            if let Some(d) = doc {
                                out.push_str(&format!("\n\n{}", d));
                            }
                            return Some((out, f.name.span));
                        }
                    }
                    for m in methods {
                        if let pace_ast::Decl::Function {
                            name: mname,
                            params,
                            return_type,
                            span: mspan,
                            ..
                        } = m
                        {
                            if span_contains(mname.span, file_id, offset) {
                                let doc = pace_driver::doc::extract_doc_comment(
                                    src,
                                    &module.comments,
                                    file_id,
                                    mspan.start as usize,
                                );
                                let sig = format_ast_fn_sig(
                                    Some(&name.name),
                                    &mname.name,
                                    params,
                                    return_type.as_ref(),
                                );
                                let mut out = format!("```pace\n{}\n```", sig);
                                if let Some(d) = doc {
                                    out.push_str(&format!("\n\n{}", d));
                                }
                                return Some((out, mname.span));
                            }
                            for (p, pty) in params {
                                if span_contains(p.span, file_id, offset) {
                                    return Some((
                                        format!(
                                            "```pace\n(parameter) {}: {}\n```",
                                            p.name,
                                            format_ast_type(pty)
                                        ),
                                        p.span,
                                    ));
                                }
                            }
                        }
                    }
                }
                pace_ast::Decl::Trait {
                    name,
                    methods,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\ntrait {}\n```", name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some((out, name.span));
                    }
                    for m in methods {
                        if let pace_ast::Decl::Function {
                            name: mname,
                            params,
                            return_type,
                            span: mspan,
                            ..
                        } = m
                            && span_contains(mname.span, file_id, offset)
                        {
                            let doc = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                file_id,
                                mspan.start as usize,
                            );
                            let sig = format_ast_fn_sig(
                                Some(&name.name),
                                &mname.name,
                                params,
                                return_type.as_ref(),
                            );
                            let mut out = format!("```pace\n{}\n```", sig);
                            if let Some(d) = doc {
                                out.push_str(&format!("\n\n{}", d));
                            }
                            return Some((out, mname.span));
                        }
                    }
                }
                pace_ast::Decl::Enum {
                    name,
                    variants,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!("```pace\nenum {}\n```", name.name);
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some((out, name.span));
                    }
                    for v in variants {
                        if span_contains(v.name.span, file_id, offset) {
                            let doc = pace_driver::doc::extract_doc_comment(
                                src,
                                &module.comments,
                                file_id,
                                v.span.start as usize,
                            );
                            let mut out = format!("```pace\n{}.{}\n```", name.name, v.name.name);
                            if let Some(d) = doc {
                                out.push_str(&format!("\n\n{}", d));
                            }
                            return Some((out, v.name.span));
                        }
                    }
                }
                pace_ast::Decl::TypeAlias {
                    name,
                    ty: target,
                    span,
                    ..
                } => {
                    if span_contains(name.span, file_id, offset) {
                        let doc = pace_driver::doc::extract_doc_comment(
                            src,
                            &module.comments,
                            file_id,
                            span.start as usize,
                        );
                        let mut out = format!(
                            "```pace\ntype {} = {}\n```",
                            name.name,
                            format_ast_type(target)
                        );
                        if let Some(d) = doc {
                            out.push_str(&format!("\n\n{}", d));
                        }
                        return Some((out, name.span));
                    }
                }
                pace_ast::Decl::Let { name, ty, span, .. }
                | pace_ast::Decl::Var { name, ty, span, .. }
                | pace_ast::Decl::Const { name, ty, span, .. }
                    if span_contains(name.span, file_id, offset) =>
                {
                    let kw = match decl {
                        pace_ast::Decl::Let { .. } => "let",
                        pace_ast::Decl::Var { .. } => "var",
                        _ => "const",
                    };
                    let ty_str = ty
                        .as_ref()
                        .map(|t| format!(": {}", format_ast_type(t)))
                        .unwrap_or_default();
                    let doc = pace_driver::doc::extract_doc_comment(
                        src,
                        &module.comments,
                        file_id,
                        span.start as usize,
                    );
                    let mut out = format!("```pace\n{} {}{}\n```", kw, name.name, ty_str);
                    if let Some(d) = doc {
                        out.push_str(&format!("\n\n{}", d));
                    }
                    return Some((out, name.span));
                }
                _ => {}
            }
        }
    }
    None
}

impl Backend {
    pub(crate) async fn hover_impl(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        let ast_info = self.analyze_uri(&uri).await;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let live_text = self.document_map.lock().await.get(&uri).cloned();
            let cursor_text = live_text.as_deref().unwrap_or(&ide.text);
            let live_offset = find_node::position_to_offset(cursor_text, position);
            if let Some(ann_hover) = annotation_hover_at(cursor_text, live_offset) {
                return Ok(Some(markdown_hover(ann_hover.to_string())));
            }
            if let Some(kw_hover) = keyword_hover_at(cursor_text, live_offset) {
                return Ok(Some(markdown_hover(kw_hover.to_string())));
            }

            let offset = find_node::position_to_offset(&ide.text, position);

            let mut best_hover: Option<&String> = None;
            let mut best_span: Option<pace_span::Span> = None;
            let mut best_len = usize::MAX;
            for (span, hover_text) in &ide.tc.hover_info {
                if span.file_id == ide.file_id
                    && offset >= span.start as usize
                    && offset <= span.end as usize
                {
                    let len = span.end.saturating_sub(span.start) as usize;
                    if len < best_len {
                        best_len = len;
                        best_hover = Some(hover_text);
                        best_span = Some(*span);
                    }
                }
            }

            let is_member_hover = best_hover
                .map(|h| {
                    h.starts_with("(field) ")
                        || (h.starts_with("fn ")
                            && h.split('(').next().is_some_and(|p| p.contains('.')))
                })
                .unwrap_or(false);

            let doc_comment = find_def_doc_at(&ide.tc, &ide.source_map, ide.file_id, offset)
                .or_else(|| {
                    if is_member_hover {
                        None
                    } else {
                        ast_info.as_ref().and_then(|(ast, sm, _, _)| {
                            ident_word_at(&ide.text, offset)
                                .and_then(|w| find_ast_doc_for_name(ast, sm, w))
                        })
                    }
                });

            if let Some(hover_text) = best_hover {
                let (enriched_sig, builtin_doc) = enrich_builtin_hover(hover_text);
                let mut md = format!("```pace\n{}\n```", enriched_sig);
                if let Some(doc) = doc_comment.as_deref().or(builtin_doc) {
                    md.push_str(&format!("\n\n{}", doc));
                }
                let range = best_span.map(|s| span_to_lsp_range(&ide.text, s));
                return Ok(Some(markdown_hover_with_range(md, range)));
            }

            if let Some((ast, sm, _, _)) = &ast_info
                && let Some((decl_hover, dspan)) = find_decl_hover_at(ast, sm, ide.file_id, offset)
            {
                let range = Some(span_to_lsp_range(&ide.text, dspan));
                return Ok(Some(markdown_hover_with_range(decl_hover, range)));
            }

            if let Some(id) = find_node::find_ident_at_offset(&ide.hir, ide.file_id, offset)
                && let Some(ty) = ide.tc.local_types.get(&id).or_else(|| ide.tc.env.get(&id))
            {
                let mut md = format!("```pace\n{}\n```", ide.tc.display_ty(ty));
                if let Some(doc) = doc_comment {
                    md.push_str(&format!("\n\n{}", doc));
                }
                return Ok(Some(markdown_hover(md)));
            }
        } else if let Some((ast, sm, _, text)) = ast_info
            && let Some(file_path) = crate::diagnostics::uri_to_path(&uri)
            && let Some(fid) = pace_driver::find_file_id_in_source_map(&sm, &file_path)
        {
            let offset = find_node::position_to_offset(&text, position);
            if let Some((decl_hover, dspan)) = find_decl_hover_at(&ast, &sm, fid, offset) {
                let range = Some(span_to_lsp_range(&text, dspan));
                return Ok(Some(markdown_hover_with_range(decl_hover, range)));
            }
        } else if let Some(text) = self.document_map.lock().await.get(&uri).cloned() {
            let offset = find_node::position_to_offset(&text, position);
            if let Some(ann_hover) = annotation_hover_at(&text, offset) {
                return Ok(Some(markdown_hover(ann_hover.to_string())));
            }
            if let Some(kw_hover) = keyword_hover_at(&text, offset) {
                return Ok(Some(markdown_hover(kw_hover.to_string())));
            }
        }

        Ok(None)
    }

    pub(crate) async fn signature_help_impl(
        &self,
        params: SignatureHelpParams,
    ) -> Result<Option<SignatureHelp>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .to_string();
        let position = params.text_document_position_params.position;

        if let Some(ide) = self.analyze_for_ide(&uri, true).await {
            let offset = find_node::position_to_offset(&ide.text, position);
            let tc = &ide.tc;
            let file_id = ide.file_id;

            let mut best_call = None;
            let mut best_len = usize::MAX;
            for (span, ty) in &tc.function_calls {
                let span_len = span.end.saturating_sub(span.start) as usize;
                if span.file_id == file_id
                    && offset >= span.start as usize
                    && offset <= span.end as usize
                    && span_len < best_len
                {
                    best_len = span_len;
                    best_call = Some((*span, ty.clone()));
                }
            }

            if let Some((span, ty)) = best_call
                && let pace_ty::Ty::Function(ref args, ref ret)
                | pace_ty::Ty::Closure(ref args, ref ret) = ty
            {
                let span_text = ide.source_map.get_source(span.file_id).unwrap_or_default();
                let mut start = (span.start as usize).min(span_text.len());
                while start > 0 && !span_text.is_char_boundary(start) {
                    start -= 1;
                }
                let mut end = offset.clamp(start, span_text.len());
                while end > start && !span_text.is_char_boundary(end) {
                    end -= 1;
                }
                let call_text = &span_text[start..end];
                let active_param = count_active_call_arg(call_text);

                // Try to recover the callee name and parameter names from resolved_member_methods or global_spans
                let callee_text = call_text.split('(').next().unwrap_or("").trim();
                let mut mangled_key = String::new();
                for (mspan, mname) in &tc.resolved_member_methods {
                    if mspan.file_id == file_id
                        && mspan.start >= span.start
                        && mspan.end <= span.end
                    {
                        mangled_key = mname.clone();
                        break;
                    }
                }
                if mangled_key.is_empty()
                    && let Some(id) = find_node::find_ident_at_offset(&ide.hir, file_id, start)
                    && let Some(gname) = tc.resolved_global_names.get(&id)
                {
                    mangled_key = gname.clone();
                }

                let param_names = tc.fn_param_names.get(&mangled_key);
                let mut param_infos = Vec::new();
                let mut param_labels = Vec::new();
                for (i, arg_ty) in args.iter().enumerate() {
                    let ty_str = tc.display_ty(arg_ty);
                    let label = if let Some(pname) = param_names.and_then(|ns| ns.get(i)) {
                        format!("{}: {}", pname, ty_str)
                    } else {
                        ty_str
                    };
                    param_labels.push(label.clone());
                    param_infos.push(ParameterInformation {
                        label: ParameterLabel::Simple(label),
                        documentation: None,
                    });
                }

                let fn_label = if callee_text.is_empty() {
                    format!("fn({}) -> {}", param_labels.join(", "), tc.display_ty(ret))
                } else {
                    format!(
                        "fn {}({}) -> {}",
                        callee_text,
                        param_labels.join(", "),
                        tc.display_ty(ret)
                    )
                };

                let doc = if !mangled_key.is_empty() {
                    find_decl_span_by_name(&ide.hir, &mangled_key)
                        .or_else(|| find_decl_span_by_name(&ide.hir, callee_text))
                        .and_then(|dspan| doc_for_span(&ide.source_map, dspan))
                } else if !callee_text.is_empty() {
                    find_decl_span_by_name(&ide.hir, callee_text)
                        .and_then(|dspan| doc_for_span(&ide.source_map, dspan))
                } else {
                    None
                };

                let sig_info = SignatureInformation {
                    label: fn_label,
                    documentation: doc,
                    parameters: Some(param_infos),
                    active_parameter: Some(active_param),
                };

                return Ok(Some(SignatureHelp {
                    signatures: vec![sig_info],
                    active_signature: Some(0),
                    active_parameter: Some(active_param),
                }));
            }
        }
        Ok(None)
    }
}

pub(crate) fn annotation_hover_at(text: &str, offset: usize) -> Option<&'static str> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = offset.min(bytes.len());
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == 0 || bytes[start - 1] != b'@' {
        return None;
    }
    let mut end = offset.min(bytes.len());
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    match &text[start..end] {
        "deprecated" => {
            Some("`@deprecated(\"reason\")` — Marks a function, type, or method as deprecated.")
        }
        "inline" => Some("`@inline` — Hints to the compiler to inline this function."),
        "link" => Some("`@link(\"lib\")` — Links a native C library for `extern fn` declarations."),
        _ => None,
    }
}

fn count_active_call_arg(call_text: &str) -> u32 {
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    let mut commas = 0u32;
    let Some(open_idx) = call_text.find('(') else {
        return 0;
    };
    for c in call_text[open_idx + 1..].chars() {
        if in_str {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    commas
}
