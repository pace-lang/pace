use crate::hir::*;
use pace_ast as ast;
use pace_span::Symbol;
use std::collections::HashMap;

#[derive(Default, Debug, Clone)]
pub struct ClosureContext {
    pub locals: std::collections::HashSet<HirId>,
    pub captures: std::collections::HashSet<HirId>,
}

/// Lowers an AST (with string names) into HIR (with unique HirIds).
pub struct LoweringContext {
    next_id: u32,
    scope: HashMap<Symbol, HirId>,
    scope_undo: Vec<(Symbol, Option<HirId>)>,
    closure_stack: Vec<ClosureContext>,
    globals: std::collections::HashSet<HirId>,
    name_spans: HashMap<HirId, pace_span::Span>,
    target_os: String,
}

mod decl;
mod expr;
mod stmt;

impl Default for LoweringContext {
    fn default() -> Self {
        Self::new()
    }
}

impl LoweringContext {
    pub fn new() -> Self {
        Self {
            next_id: 0,
            scope: HashMap::new(),
            scope_undo: Vec::new(),
            closure_stack: Vec::new(),
            globals: std::collections::HashSet::new(),
            name_spans: HashMap::new(),
            target_os: std::env::consts::OS.to_string(),
        }
    }

    pub fn with_target_os(target_os: impl Into<String>) -> Self {
        let mut ctx = Self::new();
        ctx.target_os = target_os.into();
        ctx
    }

    fn cfg_matches(&self, annotations: &[ast::Annotation]) -> Result<bool, String> {
        for annot in annotations {
            if annot.name.name.as_str() != "cfg" {
                continue;
            }
            let Some(args) = &annot.args else {
                return Err("@cfg requires an argument, e.g. @cfg(os = \"linux\")".to_string());
            };
            if args.is_empty() {
                return Err(
                    "@cfg requires at least one argument, e.g. @cfg(os = \"linux\")".to_string(),
                );
            }
            let mut matched = false;
            for arg in args {
                let key = arg.label.as_ref().map(|l| l.name.as_str()).unwrap_or("");
                if key != "os" {
                    return Err(format!(
                        "@cfg only supports 'os = \"...\"' (found '{}')",
                        if key.is_empty() {
                            "positional argument"
                        } else {
                            key
                        }
                    ));
                }
                let ast::Expr::StringLiteral(raw, _) = &arg.expr else {
                    return Err("@cfg(os = ...) requires a string literal (e.g. \"linux\", \"macos\", \"windows\")".to_string());
                };
                let val = raw.trim_matches('"').trim();
                let normalized = match val {
                    "darwin" => "macos",
                    other => other,
                };
                if !matches!(normalized, "linux" | "macos" | "windows") {
                    return Err(format!(
                        "Unsupported @cfg os '{}'; expected \"linux\", \"macos\", or \"windows\"",
                        val
                    ));
                }
                if normalized == self.target_os {
                    matched = true;
                }
            }
            if !matched {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn push_scope(&self) -> usize {
        self.scope_undo.len()
    }

    pub(super) fn pop_scope(&mut self, mark: usize) {
        while self.scope_undo.len() > mark {
            if let Some((sym, prev)) = self.scope_undo.pop() {
                match prev {
                    Some(id) => {
                        self.scope.insert(sym, id);
                    }
                    None => {
                        self.scope.remove(&sym);
                    }
                }
            }
        }
    }

    pub fn bind_local(&mut self, symbol: Symbol, id: HirId) {
        let prev = self.scope.insert(symbol, id);
        self.scope_undo.push((symbol, prev));
        if let Some(closure_ctx) = self.closure_stack.last_mut() {
            closure_ctx.locals.insert(id);
        }
    }

    pub fn bind_global(&mut self, symbol: Symbol, id: HirId) {
        let prev = self.scope.insert(symbol, id);
        self.scope_undo.push((symbol, prev));
        self.globals.insert(id);
    }

    pub fn resolve_local(&mut self, symbol: Symbol) -> Option<HirId> {
        let id = self.scope.get(&symbol).copied()?;
        if self.globals.contains(&id) {
            return Some(id);
        }
        for closure_ctx in self.closure_stack.iter_mut().rev() {
            if closure_ctx.locals.contains(&id) {
                break;
            } else {
                closure_ctx.captures.insert(id);
            }
        }
        Some(id)
    }

    pub(crate) fn generate_id(&mut self) -> HirId {
        let id = self.next_id;
        self.next_id += 1;
        HirId(id)
    }

    fn stable_module_id_base(
        module_name: &str,
        used_buckets: &mut std::collections::HashSet<u32>,
    ) -> u32 {
        // Reserve 0x8000_0000..=u32::MAX for post-lowering passes (e.g. resolve_traits).
        // Partition 0x0002_0000..0x7FFE_0000 into ~131k buckets of 16,384 IDs each.
        const BUCKET_SHIFT: u32 = 14; // 16,384 IDs per bucket
        const BUCKET_MIN: u32 = 8; // skip low IDs (0x0002_0000)
        const BUCKET_MAX: u32 = (1 << 17) - 8; // stay well below 0x8000_0000
        const BUCKET_SPAN: u32 = BUCKET_MAX - BUCKET_MIN;

        let mut h: u32 = 0x811c_9dc5;
        for b in module_name.as_bytes() {
            h ^= *b as u32;
            h = h.wrapping_mul(0x0100_0193);
        }
        let mut bucket = BUCKET_MIN + (h % BUCKET_SPAN);
        while !used_buckets.insert(bucket) {
            bucket = BUCKET_MIN + ((bucket - BUCKET_MIN + 1) % BUCKET_SPAN);
        }
        bucket << BUCKET_SHIFT
    }

    pub fn lower_program(&mut self, ast: ast::Program) -> Result<Program, String> {
        let mut modules = std::collections::BTreeMap::new();
        let mut used_buckets = std::collections::HashSet::new();

        for (name, ast_module) in ast.modules {
            self.scope.clear(); // VERY IMPORTANT: Do not leak scope across modules!
            self.scope_undo.clear();
            self.next_id = Self::stable_module_id_base(name.as_str(), &mut used_buckets);
            let mut declarations = Vec::new();
            for decl in ast_module.declarations {
                let decl_annots = match &decl {
                    ast::Decl::Import { annotations, .. }
                    | ast::Decl::Function { annotations, .. }
                    | ast::Decl::ExternConst { annotations, .. }
                    | ast::Decl::ExternBlock { annotations, .. }
                    | ast::Decl::Struct { annotations, .. }
                    | ast::Decl::Class { annotations, .. }
                    | ast::Decl::Actor { annotations, .. }
                    | ast::Decl::Trait { annotations, .. }
                    | ast::Decl::Extension { annotations, .. }
                    | ast::Decl::Enum { annotations, .. } => annotations.as_slice(),
                    _ => &[],
                };
                if !self.cfg_matches(decl_annots)? {
                    continue;
                }
                match decl {
                    ast::Decl::ExternBlock {
                        items,
                        is_private: block_private,
                        annotations: block_annots,
                        ..
                    } => {
                        for mut item in items {
                            let item_annots = match &item {
                                ast::Decl::Function { annotations, .. }
                                | ast::Decl::ExternConst { annotations, .. } => {
                                    annotations.as_slice()
                                }
                                _ => &[],
                            };
                            if !self.cfg_matches(item_annots)? {
                                continue;
                            }
                            match &mut item {
                                ast::Decl::Function {
                                    is_private,
                                    annotations,
                                    ..
                                }
                                | ast::Decl::ExternConst {
                                    is_private,
                                    annotations,
                                    ..
                                } => {
                                    *is_private &= block_private;
                                    let mut merged = block_annots.clone();
                                    merged.append(annotations);
                                    *annotations = merged;
                                }
                                _ => {}
                            }
                            if let Some(d) = self.lower_decl(item)? {
                                declarations.push(d);
                            }
                        }
                    }
                    other => {
                        if let Some(d) = self.lower_decl(other)? {
                            declarations.push(d);
                        }
                    }
                }
            }

            self.expand_derives(&mut declarations)?;

            modules.insert(
                name,
                Module {
                    name: ast_module.name,
                    file_id: ast_module.file_id,
                    declarations,
                },
            );
        }
        Ok(Program {
            modules,
            module_order: ast.module_order,
            name_spans: std::mem::take(&mut self.name_spans),
        })
    }
}
