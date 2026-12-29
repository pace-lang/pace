use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use pace_errors::{Diagnostic, Reporter};
use pace_hir::{CatchBody, ClosureBody, Decl, Expr, MatchBody, Program, Stmt};
use pace_span::SourceMap;

/// Unescapes a quoted Pace string literal into its raw UTF-8 contents.
fn unescape_pace_string(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('\'') => out.push('\''),
                Some('0') => out.push('\0'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Escapes arbitrary UTF-8 text as a double-quoted Pace string literal.
fn escape_pace_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct IncludeResolver<'a> {
    source_map: &'a SourceMap,
    reporter: &'a mut Reporter,
    embedded: BTreeSet<PathBuf>,
}

impl<'a> IncludeResolver<'a> {
    fn resolve_include_path(&self, raw_lit: &str, file_id: pace_span::FileId) -> PathBuf {
        let rel = unescape_pace_string(raw_lit);
        let p = Path::new(&rel);
        if p.is_absolute() {
            return p.to_path_buf();
        }
        if let Some(caller_path) = self.source_map.get_path(file_id)
            && let Some(parent) = Path::new(caller_path).parent()
        {
            return parent.join(p);
        }
        p.to_path_buf()
    }

    fn visit_decl(&mut self, decl: &mut Decl) {
        match decl {
            Decl::Function {
                param_defaults,
                body,
                ..
            } => {
                for def in param_defaults.iter_mut().flatten() {
                    self.visit_expr(def);
                }
                self.visit_stmts(&mut body.statements);
            }
            Decl::Let { value: Some(e), .. }
            | Decl::Var { value: Some(e), .. }
            | Decl::Const { value: e, .. }
            | Decl::Expr(e, _) => {
                self.visit_expr(e);
            }
            Decl::Let { value: None, .. } | Decl::Var { value: None, .. } => {}
            Decl::Struct {
                fields,
                static_fields,
                const_fields,
                methods,
                ..
            }
            | Decl::Class {
                fields,
                static_fields,
                const_fields,
                methods,
                ..
            } => {
                for f in fields {
                    if let Some(def) = &mut f.default_value {
                        self.visit_expr(def);
                    }
                }
                for sf in static_fields {
                    self.visit_expr(&mut sf.value);
                }
                for cf in const_fields {
                    self.visit_expr(&mut cf.value);
                }
                for m in methods {
                    self.visit_decl(m);
                }
            }
            Decl::Actor {
                fields, methods, ..
            } => {
                for f in fields {
                    if let Some(def) = &mut f.default_value {
                        self.visit_expr(def);
                    }
                }
                for m in methods {
                    self.visit_decl(m);
                }
            }
            Decl::Trait { methods, .. } | Decl::Extension { methods, .. } => {
                for m in methods {
                    self.visit_decl(m);
                }
            }
            Decl::Enum { .. }
            | Decl::Import { .. }
            | Decl::TypeAlias { .. }
            | Decl::ExternConst { .. } => {}
        }
    }

    fn visit_stmts(&mut self, stmts: &mut [Stmt]) {
        for stmt in stmts {
            self.visit_stmt(stmt);
        }
    }

    fn visit_stmt(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::Let { value: Some(e), .. }
            | Stmt::Var { value: Some(e), .. }
            | Stmt::ExprStmt(e, _)
            | Stmt::Return(Some(e), _) => self.visit_expr(e),
            Stmt::Defer(block, _) => self.visit_stmts(&mut block.statements),
            Stmt::Let { value: None, .. }
            | Stmt::Var { value: None, .. }
            | Stmt::Return(None, _)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }

    fn visit_expr(&mut self, expr: &mut Expr) {
        if let Expr::Call {
            callee,
            args,
            span,
            ..
        } = expr
            && let Expr::Ident(_, sym, _, _) = callee.as_ref()
        {
            let name = sym.as_str();
            if name == "includeString" || name == "includeBytes" {
                let is_string = name == "includeString";
                let span = *span;
                if args.len() != 1 {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "`{}` expects exactly 1 string literal path argument, got {}",
                            name,
                            args.len()
                        ))
                        .with_span(span),
                    );
                    return;
                }
                let Expr::StringLiteral(raw_path, arg_span) = &args[0].expr else {
                    self.reporter.report(
                        Diagnostic::error(format!(
                            "`{}` requires a string literal path argument",
                            name
                        ))
                        .with_span(args[0].expr.span()),
                    );
                    return;
                };
                let resolved = self.resolve_include_path(raw_path, span.file_id);
                let data = match fs::read(&resolved) {
                    Ok(d) => d,
                    Err(e) => {
                        self.reporter.report(
                            Diagnostic::error(format!(
                                "`{}` could not read '{}': {}",
                                name,
                                resolved.display(),
                                e
                            ))
                            .with_span(*arg_span),
                        );
                        return;
                    }
                };
                let canon = resolved.canonicalize().unwrap_or(resolved);
                self.embedded.insert(canon);
                if is_string {
                    match String::from_utf8(data) {
                        Ok(text) => {
                            *expr = Expr::StringLiteral(escape_pace_string_literal(&text), span);
                        }
                        Err(e) => {
                            self.reporter.report(
                                Diagnostic::error(format!(
                                    "`includeString` file is not valid UTF-8: {}",
                                    e
                                ))
                                .with_span(*arg_span),
                            );
                        }
                    }
                } else {
                    *expr = Expr::BytesLiteral(data, span);
                }
                return;
            }
        }

        match expr {
            Expr::Call { callee, args, .. } => {
                self.visit_expr(callee);
                for arg in args {
                    self.visit_expr(&mut arg.expr);
                }
            }
            Expr::BuiltinCall(_, args, _) => {
                for a in args {
                    self.visit_expr(a);
                }
            }
            Expr::InterpolatedString(parts, _) => {
                for p in parts {
                    self.visit_expr(p);
                }
            }
            Expr::Binary { left, right, .. } => {
                self.visit_expr(left);
                self.visit_expr(right);
            }
            Expr::Unary { expr: inner, .. }
            | Expr::Await(inner, _)
            | Expr::Try(inner, _)
            | Expr::ForceUnwrap(inner, _)
            | Expr::Is { expr: inner, .. }
            | Expr::AsOpt { expr: inner, .. }
            | Expr::MemberAccess { object: inner, .. }
            | Expr::OptionalMemberAccess { object: inner, .. } => self.visit_expr(inner),
            Expr::Assign { target, value, .. }
            | Expr::CompoundAssign { target, value, .. } => {
                self.visit_expr(target);
                self.visit_expr(value);
            }
            Expr::Index { target, index, .. } | Expr::OptionalIndex { target, index, .. } => {
                self.visit_expr(target);
                self.visit_expr(index);
            }
            Expr::ListLiteral(items, _) | Expr::SetLiteral(items, _) | Expr::Tuple(items, _) => {
                for item in items {
                    self.visit_expr(item);
                }
            }
            Expr::MapLiteral(entries, _) => {
                for (k, v) in entries {
                    self.visit_expr(k);
                    self.visit_expr(v);
                }
            }
            Expr::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                self.visit_expr(cond);
                self.visit_stmts(&mut then_block.statements);
                if let Some(eb) = else_block {
                    self.visit_stmts(&mut eb.statements);
                }
            }
            Expr::While { cond, body, .. } => {
                self.visit_expr(cond);
                self.visit_stmts(&mut body.statements);
            }
            Expr::Match { subject, arms, .. } => {
                self.visit_expr(subject);
                for arm in arms {
                    if let Some(guard) = &mut arm.guard {
                        self.visit_expr(guard);
                    }
                    match &mut arm.body {
                        MatchBody::Expr(e) => self.visit_expr(e),
                        MatchBody::Block(b) => self.visit_stmts(&mut b.statements),
                    }
                }
            }
            Expr::Catch { expr: inner, body, .. } => {
                self.visit_expr(inner);
                match body {
                    CatchBody::Expr(e) => self.visit_expr(e),
                    CatchBody::Block(b) => self.visit_stmts(&mut b.statements),
                }
            }
            Expr::Unsafe { block, .. } => self.visit_stmts(&mut block.statements),
            Expr::Closure { body, .. } => match body {
                ClosureBody::Expr(e) => self.visit_expr(e),
                ClosureBody::Block(b) => self.visit_stmts(&mut b.statements),
            },
            Expr::IntLiteral(..)
            | Expr::FloatLiteral(..)
            | Expr::BoolLiteral(..)
            | Expr::StringLiteral(..)
            | Expr::BytesLiteral(..)
            | Expr::Null(..)
            | Expr::Ident(..) => {}
        }
    }
}

/// Resolves all compile-time `includeString("...")` and `includeBytes("...")` calls in `hir`,
/// replacing them with literal constants and returning the canonicalized embedded file paths.
pub fn resolve_compile_time_includes(
    hir: &mut Program,
    source_map: &SourceMap,
    reporter: &mut Reporter,
) -> Vec<PathBuf> {
    let mut resolver = IncludeResolver {
        source_map,
        reporter,
        embedded: BTreeSet::new(),
    };
    for module in hir.modules.values_mut() {
        for decl in &mut module.declarations {
            resolver.visit_decl(decl);
        }
    }
    resolver.embedded.into_iter().collect()
}
