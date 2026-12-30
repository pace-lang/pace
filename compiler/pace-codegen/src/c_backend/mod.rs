mod emit;
mod types;

pub(super) use pace_mir::MirProgram;
pub(super) use pace_ty::Ty;
pub(super) use std::collections::BTreeMap;
pub(super) use std::fmt::Write as _;

/// Escapes C trigraph prefixes (`??=`, `??/`, `??'`, `??(`, `??)`, `??!`, `??<`, `??>`, `??-`)
/// inside generated C string literals to avoid `-Wtrigraphs` warnings while preserving exact byte length.
mod preamble;
mod types_and_ffi;

#[derive(Debug, Clone)]
pub struct GeneratedUnit {
    pub name: String,
    pub c_source: String,
}

#[derive(Debug, Clone)]
pub struct GeneratedProgram {
    pub header: String,
    pub module_headers: Vec<(String, String)>,
    pub units: Vec<GeneratedUnit>,
    pub uses_tls: bool,
}

pub struct CGenerator {
    pub(super) output: String,
    #[allow(clippy::type_complexity)]
    pub(super) enum_defs: std::collections::HashMap<
        pace_hir::HirId,
        Vec<(String, Option<Vec<(String, pace_ty::Ty)>>)>,
    >,
    pub(super) class_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    pub(super) vtable_classes: std::collections::HashSet<pace_hir::HirId>,
    pub(super) struct_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    pub(super) closure_env_deinits: std::collections::HashSet<String>,
    pub(super) string_pool: std::collections::HashMap<String, usize>,
    pub(super) extern_fns: std::collections::HashMap<String, pace_mir::MirExternFunction>,
    pub(super) extern_consts: std::collections::HashMap<String, pace_mir::MirExternConst>,
    pub(super) ffi_callback_trampolines: std::collections::HashMap<(String, String), String>,
    pub(super) ffi_callback_protos: Vec<String>,
    pub(super) ffi_callback_defs: Vec<String>,
    pub(super) current_fn_global_reads: std::collections::HashMap<pace_mir::Local, String>,
    pub(super) current_fn_thread_local: std::collections::HashSet<pace_mir::Local>,
    pub(super) program_is_single_threaded: bool,
    pub(super) last_emitted_line: Option<(String, usize)>,
}

impl Default for CGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl CGenerator {
    pub fn new() -> Self {
        Self {
            output: String::with_capacity(1024 * 1024),
            enum_defs: std::collections::HashMap::new(),
            class_defs: std::collections::HashMap::new(),
            vtable_classes: std::collections::HashSet::new(),
            struct_defs: std::collections::HashMap::new(),
            closure_env_deinits: std::collections::HashSet::new(),
            string_pool: std::collections::HashMap::new(),
            extern_fns: std::collections::HashMap::new(),
            extern_consts: std::collections::HashMap::new(),
            ffi_callback_trampolines: std::collections::HashMap::new(),
            ffi_callback_protos: Vec::new(),
            ffi_callback_defs: Vec::new(),
            current_fn_global_reads: std::collections::HashMap::new(),
            current_fn_thread_local: std::collections::HashSet::new(),
            program_is_single_threaded: false,
            last_emitted_line: None,
        }
    }

}

impl CGenerator {
    fn init_program_state(&mut self, program: &MirProgram) {
        self.output.clear();
        self.last_emitted_line = None;
        self.current_fn_thread_local.clear();
        self.program_is_single_threaded = Self::compute_program_is_single_threaded(program);
        self.closure_env_deinits.clear();
        self.string_pool.clear();
        self.extern_fns.clear();
        for ext in &program.extern_functions {
            self.extern_fns
                .insert(ext.mangled_name.clone(), ext.clone());
            self.extern_fns.insert(ext.c_name.clone(), ext.clone());
        }
        self.extern_consts.clear();
        for ec in &program.extern_consts {
            self.extern_consts
                .insert(ec.mangled_name.clone(), ec.clone());
            self.extern_consts.insert(ec.c_name.clone(), ec.clone());
        }
        self.enum_defs = program.enum_defs.clone();
        self.class_defs = program.class_defs.clone();
        self.vtable_classes = Self::compute_vtable_classes(program);
        self.struct_defs = program.struct_defs.clone();
        self.collect_ffi_callbacks(program);
    }

    pub fn generate(&mut self, program: &MirProgram) -> String {
        self.init_program_state(program);
        self.emit_preamble_headers();
        self.emit_extern_headers(program);
        self.collect_string_literals(program);
        self.emit_runtime_helpers_and_types(program);
        self.emit_global_var_decls(program, false);
        self.emit_extern_and_fn_decls(program);
        if !self.ffi_callback_defs.is_empty() {
            for def in &self.ffi_callback_defs {
                self.output.push_str("static ");
                self.output.push_str(def);
            }
            self.output.push('\n');
        }
        self.emit_class_deinits_and_vtables(program);
        self.emit_dyn_trait_runtime(program, true);
        for func in &program.functions {
            self.current_fn_thread_local = program
                .thread_local_locals
                .get(&func.name)
                .cloned()
                .unwrap_or_default();
            self.generate_function(func, None);
            self.output.push('\n');
        }
        self.emit_pace_init_and_main(program, None);
        self.output.clone()
    }

    pub fn generate_modules(
        &mut self,
        program: &MirProgram,
        source_map: Option<&pace_span::SourceMap>,
    ) -> GeneratedProgram {
        self.init_program_state(program);

        // 1. Emit shared header `pace_program.h`
        self.output
            .push_str("#ifndef PACE_PROGRAM_H\n#define PACE_PROGRAM_H\n\n");
        self.emit_preamble_headers();
        self.emit_extern_headers(program);
        self.output.push_str(
            "typedef struct PaceStaticString { PaceArcHeader hdr; struct PaceString str; } PaceStaticString;\n\n",
        );
        self.emit_runtime_helpers_and_types(program);
        self.emit_global_var_decls(program, true);
        self.emit_extern_decls_only(program);

        for proto in &self.ffi_callback_protos {
            self.output.push_str(proto);
            self.output.push('\n');
        }
        if !self.ffi_callback_protos.is_empty() {
            self.output.push('\n');
        }

        let mut class_ids: Vec<_> = program.class_defs.keys().copied().collect();
        class_ids.sort_by_key(|id| id.0);
        for id in &class_ids {
            self.output
                .push_str(&format!("void pace_{}_deinit(void* ptr);\n", id.0));
        }
        let mut vtable_ids: Vec<_> = program
            .class_vtables
            .keys()
            .copied()
            .filter(|id| self.vtable_classes.contains(id))
            .collect();
        vtable_ids.sort_by_key(|id| id.0);
        for id in &vtable_ids {
            self.output.push_str(&format!(
                "extern struct pace_{}_vtable pace_{}_vtable_inst;\n",
                id.0, id.0
            ));
        }
        self.output
            .push_str("void* pace_make_dyn_trait(void* data, const void* vtable);\n");
        self.output.push_str(
            "const void* pace_trait_vtable_lookup(int tag, uint32_t type_id, uint32_t trait_id);\n",
        );
        self.output
            .push_str("void* pace_any_to_dyn(PaceAny* a, uint32_t trait_id);\n");
        let mut emitted_extern_vtables = std::collections::HashSet::new();
        for (cty, trait_id, _) in &program.trait_impls {
            let (tag, type_id) = Self::any_tag_and_id(cty);
            if !emitted_extern_vtables.insert((tag, type_id, trait_id.0)) {
                continue;
            }
            self.output.push_str(&format!(
                "extern const struct pace_dyn_{}_vtable pace_dyn_vtable_{}_{}_{};\n",
                trait_id.0, tag, type_id, trait_id.0
            ));
        }
        self.output.push_str("\n#endif /* PACE_PROGRAM_H */\n");
        let header = std::mem::take(&mut self.output);

        // 2. Group functions by module name (sorted for determinism)
        let mut by_module: BTreeMap<String, Vec<&pace_mir::MirFunction>> = BTreeMap::new();
        let mut fn_to_mod: std::collections::HashMap<String, String> =
            std::collections::HashMap::with_capacity(program.functions.len());
        for func in &program.functions {
            let mod_name = program
                .function_modules
                .get(&func.name)
                .map(|s| Self::sanitize_unit_name(s))
                .unwrap_or_else(|| "__default".to_string());
            let c_fn_name = if func.name == "main" {
                "pace_main".to_string()
            } else {
                func.name.clone()
            };
            fn_to_mod.insert(c_fn_name, mod_name.clone());
            by_module.entry(mod_name).or_default().push(func);
        }

        // 2b. Emit per-module prototype headers (`pace_mod_<mod>.h`)
        let mut module_headers: Vec<(String, String)> = Vec::with_capacity(by_module.len());
        for (mod_name, funcs) in &by_module {
            self.output.clear();
            let guard = format!("PACE_MOD_{}_H", mod_name.to_ascii_uppercase());
            self.output
                .push_str(&format!("#ifndef {}\n#define {}\n\n", guard, guard));
            for func in funcs {
                self.emit_fn_proto(func);
            }
            self.output
                .push_str(&format!("\n#endif /* {} */\n", guard));
            module_headers.push((
                format!("pace_mod_{}.h", mod_name),
                std::mem::take(&mut self.output),
            ));
        }

        let mut units = Vec::with_capacity(by_module.len() + 1);
        let mut uses_tls = header.contains("pace_tls_");

        for (mod_name, funcs) in by_module {
            self.output.clear();
            self.last_emitted_line = None;
            self.emit_string_pool_for_bodies(funcs.iter().map(|f| &f.body), false);
            for func in funcs {
                if let Some(&span) = program.function_spans.get(&func.name) {
                    self.emit_line_directive(span, source_map);
                }
                self.current_fn_thread_local = program
                    .thread_local_locals
                    .get(&func.name)
                    .cloned()
                    .unwrap_or_default();
                self.generate_function(func, source_map);
                self.output.push('\n');
            }
            let body = std::mem::take(&mut self.output);
            if body.contains("pace_tls_") {
                uses_tls = true;
            }

            // Include only headers for self and referenced modules.
            let mut needed_mods: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            needed_mods.insert(mod_name.clone());
            for tok in body.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                if tok.is_empty() {
                    continue;
                }
                if let Some(target_mod) = fn_to_mod.get(tok) {
                    needed_mods.insert(target_mod.clone());
                }
            }

            let mut unit_src = String::with_capacity(body.len() + 128 + needed_mods.len() * 32);
            unit_src.push_str("#include \"pace_program.h\"\n");
            for m in needed_mods {
                unit_src.push_str(&format!("#include \"pace_mod_{}.h\"\n", m));
            }
            unit_src.push('\n');
            unit_src.push_str(&body);

            units.push(GeneratedUnit {
                name: mod_name,
                c_source: unit_src,
            });
        }

        // 3. Emit entry/runtime-glue unit (`__entry.c`)
        self.output.clear();
        self.last_emitted_line = None;
        self.current_fn_thread_local.clear();
        self.program_is_single_threaded = Self::compute_program_is_single_threaded(program);
        self.output.push_str("#include \"pace_program.h\"\n");
        for (hdr_name, _) in &module_headers {
            self.output
                .push_str(&format!("#include \"{}\"\n", hdr_name));
        }
        self.output.push('\n');
        self.emit_string_pool_for_bodies(std::iter::once(&program.main_body), false);
        self.emit_global_var_decls(program, false);
        if !self.ffi_callback_defs.is_empty() {
            for def in &self.ffi_callback_defs {
                self.output.push_str(def);
            }
            self.output.push('\n');
        }
        self.emit_class_deinits_and_vtables(program);
        self.emit_dyn_trait_runtime(program, false);
        self.emit_pace_init_and_main(program, source_map);
        if self.output.contains("pace_tls_") {
            uses_tls = true;
        }
        units.push(GeneratedUnit {
            name: "__entry".to_string(),
            c_source: std::mem::take(&mut self.output),
        });

        GeneratedProgram {
            header,
            module_headers,
            units,
            uses_tls,
        }
    }

    pub(super) fn emit_value_eq_expr(&self, ty: &Ty, lhs: &str, rhs: &str) -> String {
        match ty {
            Ty::String => format!("pace_string_equals({}, {})", lhs, rhs),
            Ty::Bytes => format!("pace_bytes_eq({}, {})", lhs, rhs),
            Ty::Struct(id) => format!("pace_eq_struct_{}({}, {})", id.0, lhs, rhs),
            Ty::Enum(id) => format!("pace_eq_enum_{}({}, {})", id.0, lhs, rhs),
            Ty::Array(_, _) => format!("(memcmp(&{}, &{}, sizeof({})) == 0)", lhs, rhs, lhs),
            Ty::Optional(inner) if Self::is_primitive_opt(ty).is_some() => {
                let _ = inner;
                format!(
                    "({}.has_value == {}.has_value && (!{}.has_value || {}.value == {}.value))",
                    lhs, rhs, lhs, lhs, rhs
                )
            }
            Ty::Optional(inner) if matches!(inner.as_ref(), Ty::String) => {
                format!("pace_string_equals({}, {})", lhs, rhs)
            }
            Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Bytes) => {
                format!("pace_bytes_eq({}, {})", lhs, rhs)
            }
            Ty::Optional(inner) if Self::is_opt_struct(ty).is_some() => {
                let inner_eq = self.emit_value_eq_expr(
                    inner,
                    &format!("{}.value", lhs),
                    &format!("{}.value", rhs),
                );
                format!(
                    "({}.has_value == {}.has_value && (!{}.has_value || {}))",
                    lhs, rhs, lhs, inner_eq
                )
            }
            Ty::Optional(inner) if Self::is_opt_enum(ty).is_some() => {
                let inner_eq = self.emit_value_eq_expr(inner, lhs, rhs);
                format!(
                    "(({}.tag == -1 && {}.tag == -1) || ({}.tag != -1 && {}.tag != -1 && {}))",
                    lhs, rhs, lhs, rhs, inner_eq
                )
            }
            Ty::Optional(inner) if Self::is_opt_result(ty) => {
                let _ = inner;
                format!(
                    "({}.is_ok == {}.is_ok && ({}.is_ok == -1 || ({}.is_ok == 1 ? {}.value == {}.value : {}.error == {}.error)))",
                    lhs, rhs, lhs, lhs, lhs, rhs, lhs, rhs
                )
            }
            _ => format!("({} == {})", lhs, rhs),
        }
    }
}
