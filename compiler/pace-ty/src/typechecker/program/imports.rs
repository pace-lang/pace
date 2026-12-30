use super::*;

impl TypeChecker {
    pub(super) fn collect_library_exports(&mut self, program: &Program) {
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

    pub(super) fn mark_module_exports(&mut self, module: &pace_hir::Module) {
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

    pub(super) fn populate_wildcard_imports(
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
