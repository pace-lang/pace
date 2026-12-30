mod emit;
mod types;

use pace_mir::MirProgram;
use pace_ty::Ty;
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Escapes C trigraph prefixes (`??=`, `??/`, `??'`, `??(`, `??)`, `??!`, `??<`, `??>`, `??-`)
/// inside generated C string literals to avoid `-Wtrigraphs` warnings while preserving exact byte length.
fn escape_c_trigraphs(s: &str) -> String {
    if !s.contains("??") {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'?'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'?'
            && matches!(
                bytes[i + 2],
                b'=' | b'/' | b'\'' | b'(' | b')' | b'!' | b'<' | b'>' | b'-'
            )
        {
            out.push_str("?\\?");
            i += 2;
        } else {
            let Some(ch) = s[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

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
    output: String,
    #[allow(clippy::type_complexity)]
    enum_defs: std::collections::HashMap<
        pace_hir::HirId,
        Vec<(String, Option<Vec<(String, pace_ty::Ty)>>)>,
    >,
    class_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    vtable_classes: std::collections::HashSet<pace_hir::HirId>,
    struct_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    closure_env_deinits: std::collections::HashSet<String>,
    string_pool: std::collections::HashMap<String, usize>,
    extern_fns: std::collections::HashMap<String, pace_mir::MirExternFunction>,
    extern_consts: std::collections::HashMap<String, pace_mir::MirExternConst>,
    ffi_callback_trampolines: std::collections::HashMap<(String, String), String>,
    ffi_callback_protos: Vec<String>,
    ffi_callback_defs: Vec<String>,
    current_fn_global_reads: std::collections::HashMap<pace_mir::Local, String>,
    current_fn_thread_local: std::collections::HashSet<pace_mir::Local>,
    program_is_single_threaded: bool,
    last_emitted_line: Option<(String, usize)>,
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

    fn compute_vtable_classes(program: &MirProgram) -> std::collections::HashSet<pace_hir::HirId> {
        let mut needed: std::collections::HashSet<pace_hir::HirId> =
            program.actor_defs.iter().copied().collect();
        for (&child, &parent) in &program.class_parents {
            needed.insert(child);
            needed.insert(parent);
        }
        let mut scan_body = |body: &pace_mir::MirBody| {
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let pace_mir::Statement::Assign(
                        _,
                        pace_mir::Rvalue::VirtualCall(_, recv, _),
                    ) = stmt
                        && let Some(Ty::Class(id) | Ty::Actor(id)) =
                            body.locals.get(recv.0 as usize)
                    {
                        needed.insert(*id);
                    }
                }
            }
        };
        for func in &program.functions {
            scan_body(&func.body);
        }
        scan_body(&program.main_body);
        needed
    }

    pub(super) fn emit_line_directive(
        &mut self,
        span: pace_span::Span,
        source_map: Option<&pace_span::SourceMap>,
    ) {
        let Some(sm) = source_map else { return };
        if span == pace_span::Span::DUMMY {
            return;
        }
        let Some((path, line)) = sm.lookup_line(span) else {
            return;
        };
        if let Some((prev_path, prev_line)) = &self.last_emitted_line
            && prev_path == path
            && *prev_line == line
        {
            return;
        }
        let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(&mut self.output, "#line {} \"{}\"", line, escaped);
        self.last_emitted_line = Some((path.to_string(), line));
    }

    fn sanitize_unit_name(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        for ch in name.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        if out.is_empty() {
            "__default".to_string()
        } else {
            out
        }
    }

    fn collect_value_deps(ty: &Ty, deps: &mut Vec<pace_hir::HirId>) {
        match ty {
            Ty::Struct(id) | Ty::Enum(id) => deps.push(*id),
            Ty::Optional(inner) => {
                Self::collect_value_deps(inner, deps);
            }
            _ => {}
        }
    }

    fn visit_value_type(
        id: pace_hir::HirId,
        program: &MirProgram,
        visited: &mut std::collections::HashSet<pace_hir::HirId>,
        visiting: &mut std::collections::HashSet<pace_hir::HirId>,
        order: &mut Vec<pace_hir::HirId>,
    ) {
        if visited.contains(&id) || !visiting.insert(id) {
            return;
        }
        let mut deps = Vec::new();
        if let Some(fields) = program.struct_defs.get(&id) {
            for f in fields {
                Self::collect_value_deps(&f.ty, &mut deps);
            }
        } else if let Some(variants) = program.enum_defs.get(&id) {
            for (_, v_fields) in variants {
                if let Some(fields) = v_fields {
                    for (_, fty) in fields {
                        Self::collect_value_deps(fty, &mut deps);
                    }
                }
            }
        }
        deps.sort_by_key(|d| d.0);
        for dep in deps {
            Self::visit_value_type(dep, program, visited, visiting, order);
        }
        visiting.remove(&id);
        visited.insert(id);
        order.push(id);
    }

    /// Order value types (`struct` and `enum`) bottom-up so embedded fields
    /// are always complete C types when their enclosing definitions are emitted.
    fn toposort_value_types(program: &MirProgram) -> Vec<pace_hir::HirId> {
        let mut ids: Vec<_> = program
            .struct_defs
            .keys()
            .chain(program.enum_defs.keys())
            .copied()
            .collect();
        ids.sort_by_key(|id| id.0);
        let mut visited = std::collections::HashSet::new();
        let mut visiting = std::collections::HashSet::new();
        let mut order = Vec::with_capacity(ids.len());
        for id in ids {
            Self::visit_value_type(id, program, &mut visited, &mut visiting, &mut order);
        }
        order
    }

    fn is_c_stdlib_symbol(name: &str) -> bool {
        matches!(
            name,
            // <stdio.h>
            "puts"
                | "putchar"
                | "getchar"
                | "printf"
                | "scanf"
                | "fprintf"
                | "sprintf"
                | "snprintf"
                | "sscanf"
                | "fscanf"
                | "fopen"
                | "fclose"
                | "fread"
                | "fwrite"
                | "fgets"
                | "fputs"
                | "fgetc"
                | "fputc"
                | "fflush"
                | "fseek"
                | "ftell"
                | "rewind"
                | "feof"
                | "ferror"
                | "clearerr"
                | "remove"
                | "rename"
                | "tmpfile"
                | "perror"
                // <string.h>
                | "strlen"
                | "strcmp"
                | "strncmp"
                | "strcpy"
                | "strncpy"
                | "strcat"
                | "strncat"
                | "strchr"
                | "strrchr"
                | "strstr"
                | "strtok"
                | "strdup"
                | "strndup"
                | "strerror"
                | "memcpy"
                | "memmove"
                | "memset"
                | "memcmp"
                | "memchr"
                // <stdlib.h>
                | "atoi"
                | "atol"
                | "atoll"
                | "atof"
                | "strtol"
                | "strtoll"
                | "strtoul"
                | "strtoull"
                | "strtod"
                | "strtof"
                | "abs"
                | "labs"
                | "llabs"
                | "rand"
                | "srand"
                | "qsort"
                | "bsearch"
                | "exit"
                | "abort"
                | "atexit"
                | "getenv"
                | "setenv"
                | "unsetenv"
                | "system"
                | "malloc"
                | "calloc"
                | "realloc"
                | "free"
                // <math.h>
                | "sin"
                | "cos"
                | "tan"
                | "asin"
                | "acos"
                | "atan"
                | "atan2"
                | "sinh"
                | "cosh"
                | "tanh"
                | "exp"
                | "exp2"
                | "log"
                | "log2"
                | "log10"
                | "pow"
                | "sqrt"
                | "cbrt"
                | "hypot"
                | "ceil"
                | "floor"
                | "round"
                | "trunc"
                | "fabs"
                | "fmin"
                | "fmax"
                | "fmod"
                | "isnan"
                | "isinf"
        )
    }

    fn emit_ffi_c_type(&self, ty: &Ty) -> String {
        match ty {
            Ty::Int => "int64_t".to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Float => "double".to_string(),
            Ty::String | Ty::CStr => "const char*".to_string(),
            Ty::Int8 => "int8_t".to_string(),
            Ty::Int16 => "int16_t".to_string(),
            Ty::Int32 => "int32_t".to_string(),
            Ty::Int64 => "int64_t".to_string(),
            Ty::UInt8 => "uint8_t".to_string(),
            Ty::UInt16 => "uint16_t".to_string(),
            Ty::UInt32 => "uint32_t".to_string(),
            Ty::UInt64 => "uint64_t".to_string(),
            Ty::Float32 => "float".to_string(),
            Ty::Ptr(inner) => {
                if **inner == Ty::Void {
                    "void*".to_string()
                } else {
                    format!("{}*", self.emit_ffi_c_type(inner))
                }
            }
            Ty::Void => "void".to_string(),
            Ty::Closure(params, ret) | Ty::Function(params, ret) => {
                let ret_str = self.emit_ffi_c_type(ret);
                let params_str = if params.is_empty() {
                    "void".to_string()
                } else {
                    params
                        .iter()
                        .map(|p| self.emit_ffi_c_type(p))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                format!("{} (*)({})", ret_str, params_str)
            }
            other => self.emit_c_type(other),
        }
    }

    fn collect_ffi_callbacks(&mut self, program: &MirProgram) {
        self.ffi_callback_trampolines.clear();
        self.ffi_callback_protos.clear();
        self.ffi_callback_defs.clear();

        let fn_has_env: std::collections::HashMap<String, bool> = program
            .functions
            .iter()
            .map(|f| (f.name.clone(), f.env_layout.is_some()))
            .collect();

        let mut bodies: Vec<&pace_mir::MirBody> = Vec::with_capacity(program.functions.len() + 1);
        bodies.push(&program.main_body);
        for f in &program.functions {
            bodies.push(&f.body);
        }

        for body in bodies {
            let mut local_fn: std::collections::HashMap<pace_mir::Local, String> =
                std::collections::HashMap::new();
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let pace_mir::Statement::Assign(pace_mir::Lvalue::Local(dst), rval) = stmt {
                        match rval {
                            pace_mir::Rvalue::GlobalRead(name) => {
                                local_fn.insert(*dst, name.clone());
                            }
                            pace_mir::Rvalue::Use(src) => {
                                if let Some(name) = local_fn.get(src).cloned() {
                                    local_fn.insert(*dst, name);
                                }
                            }
                            pace_mir::Rvalue::GlobalCall(call_name, args) => {
                                if let Some(ext) = self.extern_fns.get(call_name).cloned() {
                                    for (i, arg) in args.iter().enumerate() {
                                        if let Some(
                                            p_ty @ (Ty::Closure(cb_params, cb_ret)
                                            | Ty::Function(cb_params, cb_ret)),
                                        ) = ext.params.get(i)
                                            && let Some(fn_name) = local_fn.get(arg).cloned()
                                        {
                                            let sig_key = self.emit_ffi_c_type(p_ty);
                                            let key = (fn_name.clone(), sig_key);
                                            if self.ffi_callback_trampolines.contains_key(&key) {
                                                continue;
                                            }
                                            let cb_name = format!(
                                                "__pace_ffi_cb_{}",
                                                self.ffi_callback_trampolines.len()
                                            );
                                            let has_env =
                                                fn_has_env.get(&fn_name).copied().unwrap_or(false);
                                            let ret_c = self.emit_ffi_c_type(cb_ret);
                                            let params_decl = if cb_params.is_empty() {
                                                "void".to_string()
                                            } else {
                                                cb_params
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(j, pt)| {
                                                        format!(
                                                            "{} _p{}",
                                                            self.emit_ffi_c_type(pt),
                                                            j
                                                        )
                                                    })
                                                    .collect::<Vec<_>>()
                                                    .join(", ")
                                            };

                                            let proto =
                                                format!("{} {}({})", ret_c, cb_name, params_decl);
                                            let mut def = format!("{} {{\n", proto);
                                            let mut call_args = Vec::new();
                                            if has_env {
                                                call_args.push("NULL".to_string());
                                            }
                                            let mut str_temps = Vec::new();
                                            for (j, pt) in cb_params.iter().enumerate() {
                                                match pt {
                                                    Ty::String => {
                                                        let s_tmp = format!("_s{}", j);
                                                        def.push_str(&format!(
                                                            "    struct PaceString* {} = pace_ffi_cstr_to_pace(_p{});\n",
                                                            s_tmp, j
                                                        ));
                                                        call_args.push(s_tmp.clone());
                                                        str_temps.push(s_tmp);
                                                    }
                                                    Ty::Int | Ty::Bool => {
                                                        call_args
                                                            .push(format!("(long long)_p{}", j));
                                                    }
                                                    _ => {
                                                        call_args.push(format!("_p{}", j));
                                                    }
                                                }
                                            }
                                            let call_expr =
                                                format!("{}({})", fn_name, call_args.join(", "));
                                            if matches!(**cb_ret, Ty::Void) {
                                                def.push_str(&format!("    {};\n", call_expr));
                                                for s_tmp in &str_temps {
                                                    def.push_str(&format!(
                                                        "    pace_release({});\n",
                                                        s_tmp
                                                    ));
                                                }
                                            } else {
                                                let pace_ret_c = self.emit_c_type(cb_ret);
                                                def.push_str(&format!(
                                                    "    {} _res = {};\n",
                                                    pace_ret_c, call_expr
                                                ));
                                                for s_tmp in &str_temps {
                                                    def.push_str(&format!(
                                                        "    pace_release({});\n",
                                                        s_tmp
                                                    ));
                                                }
                                                match cb_ret.as_ref() {
                                                    Ty::Int => {
                                                        def.push_str("    return (int64_t)_res;\n")
                                                    }
                                                    Ty::Bool => {
                                                        def.push_str("    return (_res != 0);\n")
                                                    }
                                                    Ty::String => def.push_str(
                                                        "    return pace_ffi_pace_to_cstr(_res);\n",
                                                    ),
                                                    _ => def.push_str("    return _res;\n"),
                                                }
                                            }
                                            def.push_str("}\n");
                                            self.ffi_callback_trampolines.insert(key, cb_name);
                                            self.ffi_callback_protos.push(format!("{};", proto));
                                            self.ffi_callback_defs.push(def);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    fn emit_string_pool_for_bodies<'b>(
        &mut self,
        bodies: impl Iterator<Item = &'b pace_mir::MirBody>,
        emit_typedef: bool,
    ) {
        self.string_pool.clear();
        let mut ordered = Vec::new();
        for body in bodies {
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let pace_mir::Statement::Assign(
                        _,
                        pace_mir::Rvalue::Constant(pace_mir::Constant::String(val)),
                    ) = stmt
                    {
                        let unquoted = val
                            .strip_prefix('"')
                            .and_then(|s| s.strip_suffix('"'))
                            .unwrap_or(val)
                            .to_string();
                        if !self.string_pool.contains_key(&unquoted) {
                            let idx = ordered.len();
                            self.string_pool.insert(unquoted.clone(), idx);
                            ordered.push(unquoted);
                        }
                    }
                }
            }
        }

        if !ordered.is_empty() {
            if emit_typedef {
                self.output.push_str(
                    "typedef struct PaceStaticString { PaceArcHeader hdr; struct PaceString str; } PaceStaticString;\n",
                );
            }
            for (idx, lit) in ordered.iter().enumerate() {
                let escaped = escape_c_trigraphs(lit);
                self.output.push_str(&format!(
                    "static PaceStaticString __pace_str_lit_{} = {{ {{ SIZE_MAX, 1, sizeof(struct PaceString), NULL }}, {{ (char*)\"{}\", sizeof(\"{}\") - 1 }} }};\n",
                    idx, escaped, escaped
                ));
            }
            self.output.push('\n');
        }
    }

    fn collect_string_literals(&mut self, program: &MirProgram) {
        self.emit_string_pool_for_bodies(
            program
                .functions
                .iter()
                .map(|f| &f.body)
                .chain(std::iter::once(&program.main_body)),
            true,
        );

        // Forward declare extern FFI constants
        if !program.extern_consts.is_empty() {
            let mut emitted_consts = std::collections::HashSet::new();
            for ec in &program.extern_consts {
                if ec.header.is_some() || !emitted_consts.insert(ec.c_name.clone()) {
                    continue;
                }
                let c_ty = self.emit_ffi_c_type(&ec.ty);
                self.output
                    .push_str(&format!("extern const {} {};\n", c_ty, ec.c_name));
            }
            self.output.push('\n');
        }
    }

    pub(super) fn ty_has_rc_ownership(&self, ty: &Ty) -> bool {
        fn inner(
            cg: &CGenerator,
            ty: &Ty,
            visited: &mut std::collections::HashSet<pace_hir::HirId>,
        ) -> bool {
            if CGenerator::is_class_deinit_release_ty(ty) {
                return true;
            }
            match ty {
                Ty::Struct(id) => {
                    if !visited.insert(*id) {
                        return false;
                    }
                    cg.struct_defs
                        .get(id)
                        .is_some_and(|fs| fs.iter().any(|f| inner(cg, &f.ty, visited)))
                }
                Ty::Enum(id) => {
                    if !visited.insert(*id) {
                        return false;
                    }
                    cg.enum_defs.get(id).is_some_and(|vs| {
                        vs.iter().any(|(_, fs)| {
                            fs.as_ref().is_some_and(|fields| {
                                fields.iter().any(|(_, fty)| inner(cg, fty, visited))
                            })
                        })
                    })
                }
                Ty::Result(ok, err) => {
                    CGenerator::is_result_payload_arc_ptr(ok)
                        || CGenerator::is_result_payload_arc_ptr(err)
                        || inner(cg, ok, visited)
                        || inner(cg, err, visited)
                }
                Ty::Optional(opt_inner) => inner(cg, opt_inner, visited),
                _ => false,
            }
        }
        inner(self, ty, &mut std::collections::HashSet::new())
    }

    fn emit_val_rc_op(&self, expr: &str, ty: &Ty, is_retain: bool, indent: &str) -> String {
        if matches!(ty, Ty::Weak(_)) {
            let op = if is_retain {
                "pace_weak_retain"
            } else {
                "pace_weak_release"
            };
            return format!("{}{}({});\n", indent, op, expr);
        }
        if Self::is_class_deinit_release_ty(ty) {
            let op = if is_retain {
                "pace_retain"
            } else {
                "pace_release"
            };
            return format!("{}{}({});\n", indent, op, expr);
        }
        match ty {
            Ty::Struct(id) if self.ty_has_rc_ownership(ty) => {
                let op = if is_retain {
                    "retain_val"
                } else {
                    "release_val"
                };
                format!("{}pace_struct_{}_{}({});\n", indent, id.0, op, expr)
            }
            Ty::Enum(id) if self.ty_has_rc_ownership(ty) => {
                let op = if is_retain {
                    "retain_val"
                } else {
                    "release_val"
                };
                format!("{}pace_enum_{}_{}({});\n", indent, id.0, op, expr)
            }
            Ty::Result(ok, err) => {
                let ok_rc = Self::is_result_payload_arc_ptr(ok);
                let err_rc = Self::is_result_payload_arc_ptr(err);
                if !ok_rc && !err_rc {
                    return String::new();
                }
                let op = if is_retain {
                    "pace_retain"
                } else {
                    "pace_release"
                };
                let mut s = format!("{}{{ PaceResult __r = {}; ", indent, expr);
                if ok_rc && err_rc {
                    s.push_str(&format!(
                        "if (__r.is_ok == 1) {{ {}(__r.value); }} else if (__r.is_ok == 0) {{ {}(__r.error); }} }}\n",
                        op, op
                    ));
                } else if ok_rc {
                    s.push_str(&format!(
                        "if (__r.is_ok == 1) {{ {}(__r.value); }} }}\n",
                        op
                    ));
                } else {
                    s.push_str(&format!(
                        "if (__r.is_ok == 0) {{ {}(__r.error); }} }}\n",
                        op
                    ));
                }
                s
            }
            Ty::Optional(inner) if Self::is_unboxed_value_opt(ty) => match inner.as_ref() {
                Ty::Struct(id) if self.ty_has_rc_ownership(inner) => {
                    let op = if is_retain {
                        "retain_val"
                    } else {
                        "release_val"
                    };
                    format!(
                        "{}if ({}.has_value) {{ pace_struct_{}_{}({}.value); }}\n",
                        indent, expr, id.0, op, expr
                    )
                }
                Ty::Enum(id) if self.ty_has_rc_ownership(inner) => {
                    let op = if is_retain {
                        "retain_val"
                    } else {
                        "release_val"
                    };
                    format!("{}pace_enum_{}_{}({});\n", indent, id.0, op, expr)
                }
                Ty::Result(_, _) => self.emit_val_rc_op(expr, inner, is_retain, indent),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    fn program_spawns_worker_threads(program: &MirProgram) -> bool {
        fn body_calls_workers(blocks: &[pace_mir::BasicBlock]) -> bool {
            blocks.iter().any(|bb| {
                bb.statements.iter().any(|stmt| {
                    matches!(
                        stmt,
                        pace_mir::Statement::Assign(_, pace_mir::Rvalue::BuiltinCall(name, _))
                            if name == "pace_reactor_run_workers_closure"
                                || name == "pace_reactor_run_workers"
                    )
                })
            })
        }
        body_calls_workers(&program.main_body.blocks)
            || program
                .functions
                .iter()
                .any(|f| body_calls_workers(&f.body.blocks))
    }

    fn compute_program_is_single_threaded(program: &MirProgram) -> bool {
        program.actor_defs.is_empty() && !Self::program_spawns_worker_threads(program)
    }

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

    fn emit_extern_headers(&mut self, program: &MirProgram) {
        let mut seen = std::collections::HashSet::new();
        for ext in &program.extern_functions {
            if let Some(h) = &ext.header
                && seen.insert(h.clone())
            {
                Self::push_c_include(&mut self.output, h);
            }
        }
        for ec in &program.extern_consts {
            if let Some(h) = &ec.header
                && seen.insert(h.clone())
            {
                Self::push_c_include(&mut self.output, h);
            }
        }
    }

    fn push_c_include(out: &mut String, header: &str) {
        let h = header.trim();
        if h.starts_with('<') && h.ends_with('>') {
            let _ = writeln!(out, "#include {}", h);
        } else if h.starts_with("./") || h.starts_with("../") {
            let _ = writeln!(out, "#include \"{}\"", h);
        } else {
            let _ = writeln!(out, "#include <{}>", h);
        }
    }

    fn emit_preamble_headers(&mut self) {
        self.output.push_str("#include <limits.h>\n");
        self.output.push_str("#include <stdbool.h>\n");
        self.output.push_str("#include <stdint.h>\n");
        self.output.push_str("#include <stdio.h>\n");
        self.output.push_str("#include <stdlib.h>\n");
        self.output.push_str("#include <string.h>\n");
        self.output.push_str("#ifndef _WIN32\n");
        self.output.push_str("#include <pthread.h>\n");
        self.output.push_str("#endif\n");
        if self.program_is_single_threaded {
            self.output.push_str("#include <math.h>\n#include <stdio.h>\n#include \"pace_runtime.h\"\n#ifdef _WIN32\n#undef stdin\n#undef stdout\n#undef stderr\n#endif\n\n#define pace_retain(obj) pace_retain_local(obj)\n#define pace_release(obj) pace_release_local(obj)\n\nstatic inline void* pace_retain_ptr(void* p) { if (p) pace_retain_local(p); return p; }\nstatic inline void* pace_float_to_ptr(double d) { uintptr_t u = 0; memcpy(&u, &d, sizeof(double)); return (void*)u; }\nstatic inline double pace_ptr_to_float(void* p) { double d = 0.0; uintptr_t u = (uintptr_t)p; memcpy(&d, &u, sizeof(double)); return d; }\nstatic inline void* pace_ptr_null(void) { return NULL; }\nstatic inline int64_t pace_ptr_is_null(void* p) { return p == NULL ? 1 : 0; }\nstatic inline void* pace_ptr_read_ptr(void* p) { return *(void**)p; }\nstatic inline void pace_ptr_write_ptr(void* p, void* val) { *(void**)p = val; }\n\n");
        } else {
            self.output.push_str("#include <math.h>\n#include <stdio.h>\n#include \"pace_runtime.h\"\n#ifdef _WIN32\n#undef stdin\n#undef stdout\n#undef stderr\n#endif\n\n#if defined(__GNUC__) || defined(__clang__)\n#define pace_retain(obj) pace_retain_fast(obj)\n#define pace_release(obj) pace_release_fast(obj)\n#endif\n\nstatic inline void* pace_retain_ptr(void* p) { if (p) pace_retain(p); return p; }\nstatic inline void* pace_float_to_ptr(double d) { uintptr_t u = 0; memcpy(&u, &d, sizeof(double)); return (void*)u; }\nstatic inline double pace_ptr_to_float(void* p) { double d = 0.0; uintptr_t u = (uintptr_t)p; memcpy(&d, &u, sizeof(double)); return d; }\nstatic inline void* pace_ptr_null(void) { return NULL; }\nstatic inline int64_t pace_ptr_is_null(void* p) { return p == NULL ? 1 : 0; }\nstatic inline void* pace_ptr_read_ptr(void* p) { return *(void**)p; }\nstatic inline void pace_ptr_write_ptr(void* p, void* val) { *(void**)p = val; }\n\n");
        }
        self.output.push_str("typedef struct PaceClosure {\n");
        self.output.push_str("    void* func;\n");
        self.output.push_str("    void* env;\n");
        self.output.push_str("} PaceClosure;\n");
    }

    fn emit_runtime_helpers_and_types(&mut self, program: &MirProgram) {
        self.output.push_str("static inline void pace_closure_deinit(void* ptr) { PaceClosure* c = (PaceClosure*)ptr; pace_release(c->env); }\n");
        self.output.push_str(
            "static inline void pace_box_rc_deinit(void* ptr) { pace_release(*(void**)ptr); }\n\n",
        );

        self.output.push_str(
            "typedef struct PaceOptInt { int has_value; long long value; } PaceOptInt;\n",
        );
        self.output.push_str(
            "typedef struct PaceOptFloat { int has_value; double value; } PaceOptFloat;\n",
        );
        self.output.push_str(
            "typedef struct PaceOptBool { int has_value; long long value; } PaceOptBool;\n",
        );
        self.output.push_str("static inline PaceOptInt pace_opt_int_from_ptr(void* p) { return p ? (PaceOptInt){1, (long long)(intptr_t)p} : (PaceOptInt){0, 0}; }\n");
        self.output.push_str("static inline PaceOptInt pace_opt_int_from_found(void* p, int found) { return found ? (PaceOptInt){1, (long long)(intptr_t)p} : (PaceOptInt){0, 0}; }\n");
        self.output.push_str("static inline PaceOptInt pace_opt_int_from_boxed_ptr(void* p) { return p ? (PaceOptInt){1, *(long long*)p} : (PaceOptInt){0, 0}; }\n");
        self.output.push_str("static inline PaceOptInt pace_opt_int_from_boxed_ptr_take(void* p) { PaceOptInt r = p ? (PaceOptInt){1, *(long long*)p} : (PaceOptInt){0, 0}; if (p) pace_release(p); return r; }\n");
        self.output.push_str("static inline PaceOptFloat pace_opt_float_from_ptr(void* p) { return p ? (PaceOptFloat){1, *(double*)p} : (PaceOptFloat){0, 0}; }\n");
        self.output.push_str("static inline PaceOptFloat pace_opt_float_from_unboxed_ptr(void* p) { return p ? (PaceOptFloat){1, pace_ptr_to_float(p)} : (PaceOptFloat){0, 0}; }\n");
        self.output.push_str("static inline PaceOptFloat pace_opt_float_from_found(void* p, int found) { return found ? (PaceOptFloat){1, pace_ptr_to_float(p)} : (PaceOptFloat){0, 0}; }\n");
        self.output.push_str("static inline PaceOptFloat pace_opt_float_from_ptr_take(void* p) { PaceOptFloat r = p ? (PaceOptFloat){1, *(double*)p} : (PaceOptFloat){0, 0}; if (p) pace_release(p); return r; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_ptr(void* p) { return p ? (PaceOptBool){1, (long long)(intptr_t)p} : (PaceOptBool){0, 0}; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_found(void* p, int found) { return found ? (PaceOptBool){1, (long long)(intptr_t)p} : (PaceOptBool){0, 0}; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_boxed_ptr(void* p) { return p ? (PaceOptBool){1, *(long long*)p} : (PaceOptBool){0, 0}; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_boxed_ptr_take(void* p) { PaceOptBool r = p ? (PaceOptBool){1, *(long long*)p} : (PaceOptBool){0, 0}; if (p) pace_release(p); return r; }\n");
        self.output.push_str("static inline void* pace_opt_bool_to_ptr(PaceOptBool o) { return o.has_value ? (void*)(intptr_t)(o.value ? 2 : 1) : NULL; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_niche_ptr(void* p) { return p ? (PaceOptBool){1, ((intptr_t)p - 1) != 0} : (PaceOptBool){0, 0}; }\n");
        self.output.push_str("static inline PaceOptBool pace_opt_bool_from_niche_found(void* p, int found) { return (found && p) ? (PaceOptBool){1, ((intptr_t)p - 1) != 0} : (PaceOptBool){0, 0}; }\n");
        self.output.push_str("static inline double pace_unbox_float_take(void* p) { double v = *(double*)p; pace_release(p); return v; }\n");
        self.output.push_str("static inline void pace_list_push_take(struct PaceList* l, void* p) { pace_list_push(l, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_list_set_take(struct PaceList* l, long long i, void* p) { pace_list_set(l, i, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_list_insert_take(struct PaceList* l, long long i, void* p) { pace_list_insert(l, i, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_map_set_int_take(struct PaceMap* m, long long k, void* p) { pace_map_set_int(m, k, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_map_set_float_take(struct PaceMap* m, double k, void* p) { pace_map_set_float(m, k, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_map_set_str_take(struct PaceMap* m, struct PaceString* k, void* p) { pace_map_set_str(m, k, p); pace_release(p); }\n");
        self.output.push_str("static inline void pace_map_set_custom_take(struct PaceMap* m, const void* k, void* p) { pace_map_set_custom(m, k, p); pace_release(p); }\n");
        self.output.push_str("static inline struct PaceString* pace_ffi_cstr_to_pace(const char* s) { return pace_string_new(s ? s : \"\"); }\n");
        self.output.push_str("static inline const char* pace_ffi_pace_to_cstr(struct PaceString* s) { return (s && s->data) ? s->data : \"\"; }\n");
        self.output.push_str("static inline int64_t pace_ffi_cstr_len(const char* s) { return s ? (int64_t)strlen(s) : 0; }\n");
        self.output.push_str("static inline uint8_t* pace_ffi_bytes_data(struct PaceBytes* b) { return (uint8_t*)pace_bytes_data(b); }\n");
        self.output.push_str("static inline long long pace_int_div(long long a, long long b) { if (b == 0) pace_panic(\"Division by zero\"); if (a == LLONG_MIN && b == -1) pace_panic(\"Integer overflow in division\"); return a / b; }\n");
        self.output.push_str("static inline long long pace_int_mod(long long a, long long b) { if (b == 0) pace_panic(\"Modulo by zero\"); if (a == LLONG_MIN && b == -1) return 0; return a % b; }\n");
        self.output.push_str("static inline PaceOptInt pace_any_as_opt_int(struct PaceAny* a) { long long v = 0; return pace_any_try_int(a, &v) ? (PaceOptInt){1, v} : (PaceOptInt){0, 0}; }\n");
        self.output.push_str("static inline PaceOptFloat pace_any_as_opt_float(struct PaceAny* a) { double v = 0.0; return pace_any_try_float(a, &v) ? (PaceOptFloat){1, v} : (PaceOptFloat){0, 0}; }\n");
        self.output.push_str("static inline PaceOptBool pace_any_as_opt_bool(struct PaceAny* a) { long long v = 0; return pace_any_try_bool(a, &v) ? (PaceOptBool){1, v} : (PaceOptBool){0, 0}; }\n\n");

        self.output.push_str(
            "static inline int pace_class_is_subclass(uint32_t child_id, uint32_t target_id) {\n",
        );
        self.output.push_str("    uint32_t curr = child_id;\n");
        self.output.push_str("    while (1) {\n");
        self.output
            .push_str("        if (curr == target_id) return 1;\n");
        self.output.push_str("        switch (curr) {\n");
        let mut parent_pairs: Vec<_> = program.class_parents.iter().collect();
        parent_pairs.sort_by_key(|(c, _)| c.0);
        for (child, parent) in parent_pairs {
            self.output.push_str(&format!(
                "            case {}: curr = {}; break;\n",
                child.0, parent.0
            ));
        }
        self.output.push_str("            default: return 0;\n");
        self.output.push_str("        }\n");
        self.output.push_str("    }\n");
        self.output.push_str("}\n\n");

        self.enum_defs = program.enum_defs.clone();
        self.class_defs = program.class_defs.clone();
        self.vtable_classes = Self::compute_vtable_classes(program);
        self.struct_defs = program.struct_defs.clone();

        // Emit fixed-size inline array wrapper structs (PaceArr_*) before value structs that embed them.
        {
            fn collect_arrays(
                ty: &Ty,
                seen: &mut std::collections::HashSet<String>,
                out: &mut Vec<(String, Ty, usize)>,
            ) {
                match ty {
                    Ty::Array(elem, len) => {
                        collect_arrays(elem, seen, out);
                        let name = CGenerator::array_c_struct_name(elem, *len);
                        if seen.insert(name.clone()) {
                            out.push((name, (**elem).clone(), *len));
                        }
                    }
                    Ty::Optional(inner)
                    | Ty::List(inner)
                    | Ty::Set(inner)
                    | Ty::Future(inner)
                    | Ty::Weak(inner)
                    | Ty::Ptr(inner) => collect_arrays(inner, seen, out),
                    Ty::Map(k, v) | Ty::Result(k, v) => {
                        collect_arrays(k, seen, out);
                        collect_arrays(v, seen, out);
                    }
                    _ => {}
                }
            }
            let mut seen_arrs = std::collections::HashSet::new();
            let mut arr_defs = Vec::new();
            for fields in program.struct_defs.values() {
                for f in fields {
                    collect_arrays(&f.ty, &mut seen_arrs, &mut arr_defs);
                }
            }
            for fields in program.class_defs.values() {
                for f in fields {
                    collect_arrays(&f.ty, &mut seen_arrs, &mut arr_defs);
                }
            }
            for variants in program.enum_defs.values() {
                for (_, vfields) in variants {
                    if let Some(fs) = vfields {
                        for (_, fty) in fs {
                            collect_arrays(fty, &mut seen_arrs, &mut arr_defs);
                        }
                    }
                }
            }
            for (_, gty) in &program.global_vars {
                collect_arrays(gty, &mut seen_arrs, &mut arr_defs);
            }
            for f in &program.functions {
                collect_arrays(&f.return_type, &mut seen_arrs, &mut arr_defs);
                for l in &f.body.locals {
                    collect_arrays(l, &mut seen_arrs, &mut arr_defs);
                }
            }
            for l in &program.main_body.locals {
                collect_arrays(l, &mut seen_arrs, &mut arr_defs);
            }
            let scan_body = |body: &pace_mir::MirBody,
                             seen: &mut std::collections::HashSet<String>,
                             out: &mut Vec<(String, Ty, usize)>| {
                for bb in &body.blocks {
                    for stmt in &bb.statements {
                        if let pace_mir::Statement::Assign(_, rval) = stmt {
                            match rval {
                                pace_mir::Rvalue::SizeOf(ty) | pace_mir::Rvalue::AlignOf(ty) => {
                                    collect_arrays(ty, seen, out);
                                }
                                pace_mir::Rvalue::ArrayNew(elem, len, _) => {
                                    collect_arrays(
                                        &Ty::Array(Box::new(elem.clone()), *len),
                                        seen,
                                        out,
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
            };
            for f in &program.functions {
                scan_body(&f.body, &mut seen_arrs, &mut arr_defs);
            }
            scan_body(&program.main_body, &mut seen_arrs, &mut arr_defs);
            for (name, elem, len) in arr_defs {
                self.output.push_str(&format!(
                    "struct {} {{ {} data[{}]; }};\n",
                    name,
                    self.emit_c_type(&elem),
                    len
                ));
            }
            if !seen_arrs.is_empty() {
                self.output.push('\n');
            }
        }

        for id in Self::toposort_value_types(program) {
            let layout = program.type_layouts.get(&id).copied().unwrap_or_default();
            if let Some(fields) = program.struct_defs.get(&id) {
                if layout.packed {
                    self.output
                        .push_str("#ifdef _MSC_VER\n#pragma pack(push, 1)\n#endif\n");
                }
                if let Some(align) = layout.align {
                    self.output.push_str(&format!(
                        "struct\n#ifdef _MSC_VER\n__declspec(align({}))\n#else\n__attribute__((aligned({})))\n#endif\npace_{} {{\n",
                        align, align, id.0
                    ));
                } else {
                    self.output.push_str(&format!("struct pace_{} {{\n", id.0));
                }
                for pace_ty::ResolvedField {
                    name: fname,
                    ty: fty,
                    ..
                } in fields
                {
                    self.output
                        .push_str(&format!("    {} {};\n", self.emit_c_type(fty), fname));
                }
                if layout.packed {
                    self.output
                        .push_str("}\n#ifndef _MSC_VER\n__attribute__((packed))\n#endif\n;\n#ifdef _MSC_VER\n#pragma pack(pop)\n#endif\n");
                } else {
                    self.output.push_str("};\n");
                }
                self.output.push_str(&format!(
                    "typedef struct PaceOpt_struct_{} {{ int has_value; struct pace_{} value; }} PaceOpt_struct_{};\n\n",
                    id.0, id.0, id.0
                ));
                if fields.iter().any(|f| self.ty_has_rc_ownership(&f.ty)) {
                    self.output.push_str(&format!(
                        "static inline void pace_struct_{}_retain_val(struct pace_{} val) {{\n",
                        id.0, id.0
                    ));
                    for f in fields {
                        let op_str =
                            self.emit_val_rc_op(&format!("val.{}", f.name), &f.ty, true, "    ");
                        self.output.push_str(&op_str);
                    }
                    self.output.push_str("}\n");
                    self.output.push_str(&format!(
                        "static inline void pace_struct_{}_release_val(struct pace_{} val) {{\n",
                        id.0, id.0
                    ));
                    for f in fields {
                        let op_str =
                            self.emit_val_rc_op(&format!("val.{}", f.name), &f.ty, false, "    ");
                        self.output.push_str(&op_str);
                    }
                    self.output.push_str("}\n");
                    self.output.push_str(&format!(
                        "static inline struct pace_{} pace_struct_{}_unbox_retain(void* ptr) {{\n    struct pace_{} v = *(struct pace_{}*)ptr;\n    pace_struct_{}_retain_val(v);\n    return v;\n}}\n",
                        id.0, id.0, id.0, id.0, id.0
                    ));
                    self.output.push_str(&format!(
                        "static inline void pace_struct_{}_box_deinit(void* ptr) {{\n    pace_struct_{}_release_val(*(struct pace_{}*)ptr);\n}}\n",
                        id.0, id.0, id.0
                    ));
                    self.output.push_str(&format!(
                        "static inline void* pace_struct_{}_box_alloc(struct pace_{} val) {{\n    struct pace_{}* s = (struct pace_{}*)pace_alloc(sizeof(struct pace_{}), pace_struct_{}_box_deinit);\n    *s = val;\n    pace_struct_{}_retain_val(*s);\n    return s;\n}}\n\n",
                        id.0, id.0, id.0, id.0, id.0, id.0, id.0
                    ));
                } else {
                    self.output.push_str(&format!(
                        "static inline void* pace_struct_{}_box_alloc(struct pace_{} val) {{\n    struct pace_{}* s = (struct pace_{}*)pace_alloc(sizeof(struct pace_{}), NULL);\n    *s = val;\n    return s;\n}}\n\n",
                        id.0, id.0, id.0, id.0, id.0
                    ));
                }
            } else if let Some(variants) = program.enum_defs.get(&id) {
                self.output.push_str(&format!("struct pace_{} {{\n", id.0));
                if layout.repr_c {
                    self.output.push_str("    int32_t tag;\n");
                } else {
                    self.output.push_str("    long long tag;\n");
                }
                let has_payload = variants.iter().any(|(_, v_fields)| v_fields.is_some());
                if has_payload {
                    self.output.push_str("    union {\n");
                    for (v_name, v_fields) in variants {
                        if let Some(fields) = v_fields {
                            self.output.push_str("        struct {\n");
                            for (fname, fty) in fields {
                                self.output.push_str(&format!(
                                    "            {} {};\n",
                                    self.emit_c_type(fty),
                                    fname
                                ));
                            }
                            self.output.push_str(&format!("        }} {};\n", v_name));
                        }
                    }
                    self.output.push_str("    } payload;\n");
                }
                self.output.push_str("};\n\n");
                let has_rc = variants.iter().any(|(_, fs)| {
                    fs.as_ref()
                        .is_some_and(|v| v.iter().any(|(_, fty)| self.ty_has_rc_ownership(fty)))
                });
                if has_rc {
                    for (fn_suffix, is_retain) in [("retain_val", true), ("release_val", false)] {
                        self.output.push_str(&format!(
                            "static inline void pace_enum_{}_{}(struct pace_{} val) {{\n    switch (val.tag) {{\n",
                            id.0, fn_suffix, id.0
                        ));
                        for (tag_idx, (v_name, v_fields)) in variants.iter().enumerate() {
                            if let Some(fields) = v_fields
                                && fields.iter().any(|(_, fty)| self.ty_has_rc_ownership(fty))
                            {
                                self.output
                                    .push_str(&format!("        case {}:\n", tag_idx));
                                for (fname, fty) in fields {
                                    let op_str = self.emit_val_rc_op(
                                        &format!("val.payload.{}.{}", v_name, fname),
                                        fty,
                                        is_retain,
                                        "            ",
                                    );
                                    self.output.push_str(&op_str);
                                }
                                self.output.push_str("            break;\n");
                            }
                        }
                        self.output.push_str("        default: break;\n    }\n}\n");
                    }
                    self.output.push_str(&format!(
                        "static inline struct pace_{} pace_enum_{}_unbox_retain(void* ptr) {{\n    struct pace_{} v = *(struct pace_{}*)ptr;\n    pace_enum_{}_retain_val(v);\n    return v;\n}}\n",
                        id.0, id.0, id.0, id.0, id.0
                    ));
                    self.output.push_str(&format!(
                        "static inline void pace_enum_{}_box_deinit(void* ptr) {{\n    pace_enum_{}_release_val(*(struct pace_{}*)ptr);\n}}\n",
                        id.0, id.0, id.0
                    ));
                    self.output.push_str(&format!(
                        "static inline void* pace_enum_{}_box_alloc(struct pace_{} val) {{\n    struct pace_{}* e = (struct pace_{}*)pace_alloc(sizeof(struct pace_{}), pace_enum_{}_box_deinit);\n    *e = val;\n    pace_enum_{}_retain_val(*e);\n    return e;\n}}\n\n",
                        id.0, id.0, id.0, id.0, id.0, id.0, id.0
                    ));
                } else {
                    self.output.push_str(&format!(
                        "static inline void* pace_enum_{}_box_alloc(struct pace_{} val) {{\n    struct pace_{}* e = (struct pace_{}*)pace_alloc(sizeof(struct pace_{}), NULL);\n    *e = val;\n    return e;\n}}\n\n",
                        id.0, id.0, id.0, id.0, id.0
                    ));
                }
            }
        }

        for func in &program.functions {
            if let Some(env_layout) = &func.env_layout {
                self.output
                    .push_str(&format!("struct __Env_{} {{\n", func.name));
                for (local, ty) in env_layout {
                    self.output
                        .push_str(&format!("    {} _{};\n", self.emit_c_type(ty), local.0));
                }
                self.output.push_str("};\n");
                let rc_locals: Vec<_> = env_layout
                    .iter()
                    .filter(|(_, ty)| Self::is_closure_env_release_ty(ty))
                    .map(|(l, _)| *l)
                    .collect();
                if !rc_locals.is_empty() {
                    self.closure_env_deinits.insert(func.name.clone());
                    self.output.push_str(&format!(
                        "static inline void __Env_{}_deinit(void* ptr) {{\n    struct __Env_{}* env = (struct __Env_{}*)ptr;\n",
                        func.name, func.name, func.name
                    ));
                    for local in rc_locals {
                        self.output
                            .push_str(&format!("    pace_release(env->_{});\n", local.0));
                    }
                    self.output.push_str("}\n");
                    self.output.push_str(&format!(
                        "static inline void __Env_{}_deinit_closure(PaceClosure* c) {{\n    if (c && c->env) __Env_{}_deinit(c->env);\n}}\n",
                        func.name, func.name
                    ));
                }
                self.output.push('\n');
            }
        }

        let mut struct_ids: Vec<_> = program.struct_defs.keys().copied().collect();
        struct_ids.sort_by_key(|id| id.0);
        let mut enum_ids: Vec<_> = program.enum_defs.keys().copied().collect();
        enum_ids.sort_by_key(|id| id.0);

        // Forward declarations and equality helpers for structs & enums
        for id in &struct_ids {
            self.output.push_str(&format!(
                "static int pace_eq_struct_{}(struct pace_{} a, struct pace_{} b);\n",
                id.0, id.0, id.0
            ));
        }
        for id in &enum_ids {
            self.output.push_str(&format!(
                "static int pace_eq_enum_{}(struct pace_{} a, struct pace_{} b);\n",
                id.0, id.0, id.0
            ));
        }
        for id in &struct_ids {
            let fields = &program.struct_defs[id];
            self.output.push_str(&format!(
                "static int pace_eq_struct_{}(struct pace_{} a, struct pace_{} b) {{\n",
                id.0, id.0, id.0
            ));
            for f in fields {
                let lhs = format!("a.{}", f.name);
                let rhs = format!("b.{}", f.name);
                let eq_expr = self.emit_value_eq_expr(&f.ty, &lhs, &rhs);
                self.output
                    .push_str(&format!("    if (!({})) return 0;\n", eq_expr));
            }
            self.output.push_str("    return 1;\n}\n\n");
        }
        // Hashable key ops for tuple structs used as Map/Set keys
        let is_hashable_struct =
            |sid: pace_hir::HirId,
             defs: &std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>|
             -> bool {
                fn check(
                    ty: &Ty,
                    defs: &std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
                ) -> bool {
                    match ty {
                        Ty::Int | Ty::Float | Ty::String | Ty::Bool => true,
                        Ty::Struct(id) => defs
                            .get(id)
                            .is_some_and(|fs| fs.iter().all(|f| check(&f.ty, defs))),
                        _ => false,
                    }
                }
                check(&Ty::Struct(sid), defs)
            };
        let mut key_struct_ids: Vec<_> = struct_ids
            .iter()
            .copied()
            .filter(|id| is_hashable_struct(*id, &program.struct_defs))
            .collect();
        key_struct_ids.sort_by_key(|id| id.0);
        for id in &key_struct_ids {
            self.output.push_str(&format!(
                "static uint64_t pace_hash_struct_{}(const void* p);\n",
                id.0
            ));
        }
        for id in &key_struct_ids {
            let fields = &program.struct_defs[id];
            self.output.push_str(&format!(
                "static uint64_t pace_hash_struct_{}(const void* p) {{\n    const struct pace_{}* s = (const struct pace_{}*)p;\n    uint64_t h = 0;\n",
                id.0, id.0, id.0
            ));
            for f in fields {
                let expr = match &f.ty {
                    Ty::Int | Ty::Bool => format!("pace_hash_int_pub((int64_t)s->{})", f.name),
                    Ty::Float => format!("pace_hash_float_pub(s->{})", f.name),
                    Ty::String => format!("pace_hash_str_pub(s->{})", f.name),
                    Ty::Struct(fid) => format!("pace_hash_struct_{}(&s->{})", fid.0, f.name),
                    _ => "0".to_string(),
                };
                self.output
                    .push_str(&format!("    h = pace_hash_combine(h, {});\n", expr));
            }
            self.output.push_str("    return h;\n}\n");
            self.output.push_str(&format!(
                "static int pace_key_eq_struct_{}(const void* a, const void* b) {{\n    return pace_eq_struct_{}(*(const struct pace_{}*)a, *(const struct pace_{}*)b);\n}}\n",
                id.0, id.0, id.0, id.0
            ));
            fn emit_retain_fields(
                out: &mut String,
                prefix: &str,
                fields: &[pace_ty::ResolvedField],
                defs: &std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
            ) {
                for f in fields {
                    let path = format!("{}.{}", prefix, f.name);
                    match &f.ty {
                        Ty::String => out.push_str(&format!("    pace_retain({});\n", path)),
                        Ty::Struct(fid) => {
                            if let Some(sub) = defs.get(fid) {
                                emit_retain_fields(out, &path, sub, defs);
                            }
                        }
                        _ => {}
                    }
                }
            }
            fn emit_release_fields(
                out: &mut String,
                prefix: &str,
                fields: &[pace_ty::ResolvedField],
                defs: &std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
            ) {
                for f in fields {
                    let path = format!("{}.{}", prefix, f.name);
                    match &f.ty {
                        Ty::String => out.push_str(&format!("    pace_release({});\n", path)),
                        Ty::Struct(fid) => {
                            if let Some(sub) = defs.get(fid) {
                                emit_release_fields(out, &path, sub, defs);
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.output.push_str(&format!(
                "static void* pace_key_clone_struct_{}(const void* p) {{\n    struct pace_{}* d = (struct pace_{}*)pace_raw_calloc(1, sizeof(struct pace_{}));\n    *d = *(const struct pace_{}*)p;\n",
                id.0, id.0, id.0, id.0, id.0
            ));
            emit_retain_fields(&mut self.output, "(*d)", fields, &program.struct_defs);
            self.output.push_str("    return d;\n}\n");
            self.output.push_str(&format!(
                "static void pace_key_deinit_struct_{}(void* p) {{\n    struct pace_{}* d = (struct pace_{}*)p;\n",
                id.0, id.0, id.0
            ));
            emit_release_fields(&mut self.output, "(*d)", fields, &program.struct_defs);
            self.output.push_str("    pace_raw_free(d);\n}\n");
            self.output.push_str(&format!(
                "static const PaceKeyOps pace_key_ops_{} = {{ pace_hash_struct_{}, pace_key_eq_struct_{}, pace_key_clone_struct_{}, pace_key_deinit_struct_{} }};\n\n",
                id.0, id.0, id.0, id.0, id.0
            ));
        }
        for id in &enum_ids {
            let variants = &program.enum_defs[id];
            self.output.push_str(&format!(
                "static int pace_eq_enum_{}(struct pace_{} a, struct pace_{} b) {{\n",
                id.0, id.0, id.0
            ));
            self.output.push_str("    if (a.tag != b.tag) return 0;\n");
            self.output.push_str("    switch (a.tag) {\n");
            for (tag_idx, (v_name, v_fields)) in variants.iter().enumerate() {
                if let Some(fields) = v_fields {
                    self.output
                        .push_str(&format!("        case {}:\n", tag_idx));
                    for (fname, fty) in fields {
                        let lhs = format!("a.payload.{}.{}", v_name, fname);
                        let rhs = format!("b.payload.{}.{}", v_name, fname);
                        let eq_expr = self.emit_value_eq_expr(fty, &lhs, &rhs);
                        self.output
                            .push_str(&format!("            if (!({})) return 0;\n", eq_expr));
                    }
                    self.output.push_str("            return 1;\n");
                }
            }
            self.output
                .push_str("        default: return 1;\n    }\n}\n\n");
        }

        let mut class_ids: Vec<_> = program.class_defs.keys().copied().collect();
        class_ids.sort_by_key(|id| id.0);
        let mut vtable_ids: Vec<_> = program
            .class_vtables
            .keys()
            .copied()
            .filter(|id| self.vtable_classes.contains(id))
            .collect();
        vtable_ids.sort_by_key(|id| id.0);

        // Forward declarations of class structs
        for id in &class_ids {
            self.output.push_str(&format!("struct pace_{};\n", id.0));
        }
        self.output.push('\n');

        // Emit dyn Trait vtable and fat-pointer structs
        self.output.push_str(
            "struct pace_dyn_obj { void* data; const void* vtable; };\n\
             static inline void pace_dyn_obj_deinit(void* ptr) {\n\
                 struct pace_dyn_obj* o = (struct pace_dyn_obj*)ptr;\n\
                 if (o && o->data) { pace_release(o->data); o->data = NULL; }\n\
             }\n\n",
        );
        let mut trait_ids: Vec<_> = program.trait_vtables.keys().copied().collect();
        trait_ids.sort_by_key(|id| id.0);
        for tid in &trait_ids {
            let methods = &program.trait_vtables[tid];
            self.output
                .push_str(&format!("struct pace_dyn_{}_vtable {{\n", tid.0));
            for (i, mty) in methods.iter().enumerate() {
                if let Ty::Function(params, ret) = mty {
                    self.output
                        .push_str(&format!("    {} (*m{})(void*", self.emit_c_type(ret), i));
                    for p in params.iter().skip(1) {
                        self.output.push_str(&format!(", {}", self.emit_c_type(p)));
                    }
                    self.output.push_str(");\n");
                }
            }
            self.output.push_str("};\n");
            self.output.push_str(&format!(
                "struct pace_dyn_{} {{ void* data; const struct pace_dyn_{}_vtable* vtable; }};\n\n",
                tid.0, tid.0
            ));
        }

        for id in &vtable_ids {
            let methods = &program.class_vtables[id];
            self.output
                .push_str(&format!("struct pace_{}_vtable {{\n", id.0));
            for (i, pace_ty::VTableEntry { ty, .. }) in methods.iter().enumerate() {
                if let Ty::Function(params, ret) = ty {
                    self.output
                        .push_str(&format!("    {} (*m{})(", self.emit_c_type(ret), i));
                    if params.is_empty() {
                        self.output.push_str("void");
                    } else {
                        for (j, p) in params.iter().enumerate() {
                            if j > 0 {
                                self.output.push_str(", ");
                            }
                            self.output.push_str(&self.emit_c_type(p));
                        }
                    }
                    self.output.push_str(");\n");
                }
            }
            self.output.push_str("};\n\n");
        }

        for id in &class_ids {
            let fields = &program.class_defs[id];
            self.output.push_str(&format!("struct pace_{} {{\n", id.0));
            if self.vtable_classes.contains(id) {
                self.output
                    .push_str(&format!("    struct pace_{}_vtable* vtable;\n", id.0));
            }
            if program.actor_defs.contains(id) {
                self.output
                    .push_str("    pthread_mutex_t __mailbox_mutex;\n");
                self.output.push_str("    void* __mailbox_head;\n");
                self.output.push_str("    void* __mailbox_tail;\n");
                self.output.push_str("    int __is_running;\n");
            }
            for pace_ty::ResolvedField {
                name: fname,
                ty: fty,
                ..
            } in fields
            {
                self.output
                    .push_str(&format!("    {} {};\n", self.emit_c_type(fty), fname));
            }
            self.output.push_str("};\n\n");
        }
    }

    fn emit_global_var_decls(&mut self, program: &MirProgram, is_extern: bool) {
        for (name, ty) in &program.global_vars {
            let c_ty = self.emit_c_type(ty);
            if is_extern {
                self.output
                    .push_str(&format!("extern {} {};\n", c_ty, name));
            } else {
                self.output.push_str(&format!("{} {};\n", c_ty, name));
            }
        }
        if !program.global_vars.is_empty() {
            self.output.push('\n');
        }
    }

    fn emit_extern_decls_only(&mut self, program: &MirProgram) {
        // Forward declare extern FFI functions
        if !program.extern_functions.is_empty() {
            let mut emitted_externs = std::collections::HashSet::new();
            for ext in &program.extern_functions {
                if ext.header.is_some()
                    || Self::is_c_stdlib_symbol(&ext.c_name)
                    || !emitted_externs.insert(ext.c_name.clone())
                {
                    continue;
                }
                let ret_ty = self.emit_ffi_c_type(&ext.return_type);
                self.output
                    .push_str(&format!("extern {} {}(", ret_ty, ext.c_name));
                if ext.params.is_empty() {
                    self.output.push_str("void");
                } else {
                    for (i, p) in ext.params.iter().enumerate() {
                        if i > 0 {
                            self.output.push_str(", ");
                        }
                        self.output.push_str(&self.emit_ffi_c_type(p));
                    }
                }
                self.output.push_str(");\n");
            }
            self.output.push('\n');
        }

        // Forward declare extern FFI constants
        if !program.extern_consts.is_empty() {
            let mut emitted_consts = std::collections::HashSet::new();
            for ec in &program.extern_consts {
                if ec.header.is_some() || !emitted_consts.insert(ec.c_name.clone()) {
                    continue;
                }
                let c_ty = self.emit_ffi_c_type(&ec.ty);
                self.output
                    .push_str(&format!("extern const {} {};\n", c_ty, ec.c_name));
            }
            self.output.push('\n');
        }
    }

    fn emit_fn_proto(&mut self, func: &pace_mir::MirFunction) {
        let func_name = if func.name == "main" {
            "pace_main"
        } else {
            &func.name
        };
        let ret_ty = if func.is_async {
            "void*".to_string()
        } else {
            self.emit_c_type(&func.return_type)
        };
        self.output.push_str(&format!("{} {}(", ret_ty, func_name));
        if func.env_layout.is_some() {
            self.output.push_str("void* __env");
            if !func.params.is_empty() {
                self.output.push_str(", ");
            }
        } else if func.params.is_empty() {
            self.output.push_str("void");
        }

        for (i, p) in func.params.iter().enumerate() {
            if i > 0 {
                self.output.push_str(", ");
            }
            let c_ty = self.emit_c_type(&func.body.locals[p.0 as usize]);
            self.output.push_str(&format!("{} _{}", c_ty, i));
        }
        self.output.push_str(");\n");
    }

    fn emit_extern_and_fn_decls(&mut self, program: &MirProgram) {
        self.emit_extern_decls_only(program);
        for func in &program.functions {
            self.emit_fn_proto(func);
        }
        self.output.push('\n');
    }

    fn emit_class_deinits_and_vtables(&mut self, program: &MirProgram) {
        let mut class_ids: Vec<_> = program.class_defs.keys().copied().collect();
        class_ids.sort_by_key(|id| id.0);
        let mut vtable_ids: Vec<_> = program
            .class_vtables
            .keys()
            .copied()
            .filter(|id| self.vtable_classes.contains(id))
            .collect();
        vtable_ids.sort_by_key(|id| id.0);

        // Emit class ARC deinit functions after user method forward declarations so
        // optional `fn deinit()` hooks can be called before releasing refcounted fields.
        for id in &class_ids {
            let fields = &program.class_defs[id];
            self.output
                .push_str(&format!("void pace_{}_deinit(void* ptr) {{\n", id.0));
            self.output.push_str(&format!(
                "    struct pace_{}* self = (struct pace_{}*)ptr;\n",
                id.0, id.0
            ));
            if let Some(vt) = program.class_vtables.get(id)
                && let Some(entry) = vt.iter().find(|e| {
                    e.name == "deinit"
                        && matches!(&e.ty, Ty::Function(params, ret) if params.len() == 1 && **ret == Ty::Void)
                })
            {
                self.output
                    .push_str(&format!("    {}((void*)self);\n", entry.mangled_name));
            }
            for pace_ty::ResolvedField {
                name: fname,
                ty: fty,
                ..
            } in fields
            {
                if Self::is_class_deinit_release_ty(fty) {
                    let rel_fn = Self::release_fn_for_ty(fty);
                    self.output
                        .push_str(&format!("    {}(self->{});\n", rel_fn, fname));
                }
            }
            if program.actor_defs.contains(id) {
                self.output
                    .push_str("    pace_actor_deinit_mailbox((void*)self);\n");
            }
            self.output.push_str("}\n\n");
        }

        // V-Table globals
        for id in &vtable_ids {
            let methods = &program.class_vtables[id];
            self.output.push_str(&format!(
                "struct pace_{}_vtable pace_{}_vtable_inst = {{\n",
                id.0, id.0
            ));
            for pace_ty::VTableEntry {
                mangled_name: func_name,
                ..
            } in methods
            {
                if func_name.is_empty() {
                    self.output.push_str("    NULL,\n");
                } else {
                    self.output.push_str(&format!("    {},\n", func_name));
                }
            }
            self.output.push_str("};\n\n");
        }

        // dyn Trait helpers, trampolines, and vtables are emitted by caller
    }

    fn emit_dyn_trait_runtime(&mut self, program: &MirProgram, is_static: bool) {
        let linkage = if is_static { "static " } else { "" };
        self.output.push_str(&format!(
            "{}void* pace_make_dyn_trait(void* data, const void* vtable) {{\n\
                 struct pace_dyn_obj* o = (struct pace_dyn_obj*)pace_alloc(sizeof(struct pace_dyn_obj), pace_dyn_obj_deinit);\n\
                 o->data = data;\n\
                 o->vtable = vtable;\n\
                 return (void*)o;\n\
             }}\n\n",
            linkage
        ));

        let mut emitted_vtables = std::collections::HashSet::new();
        for (cty, trait_id, impl_names) in &program.trait_impls {
            let (tag, type_id) = Self::any_tag_and_id(cty);
            if !emitted_vtables.insert((tag, type_id, trait_id.0)) {
                continue;
            }
            let Some(trait_sigs) = program.trait_vtables.get(trait_id) else {
                continue;
            };
            for (slot, (mty, impl_name)) in trait_sigs.iter().zip(impl_names.iter()).enumerate() {
                if let Ty::Function(params, ret) = mty {
                    let ret_c = self.emit_c_type(ret);
                    let tramp_name =
                        format!("pace_dyn_tramp_{}_{}_{}_{}", tag, type_id, trait_id.0, slot);
                    self.output
                        .push_str(&format!("static {} {}(void* self_ptr", ret_c, tramp_name));
                    for (j, p) in params.iter().skip(1).enumerate() {
                        self.output
                            .push_str(&format!(", {} a{}", self.emit_c_type(p), j));
                    }
                    self.output.push_str(") {\n    ");
                    if **ret != Ty::Void {
                        self.output.push_str("return ");
                    }
                    let self_arg = match cty {
                        Ty::Struct(id) | Ty::Enum(id) => {
                            format!("*(struct pace_{}*)self_ptr", id.0)
                        }
                        Ty::Class(id) | Ty::Actor(id) => format!("(struct pace_{}*)self_ptr", id.0),
                        _ => {
                            let c_ty = self.emit_c_type(cty);
                            if c_ty.contains('*') {
                                format!("({})self_ptr", c_ty)
                            } else if c_ty == "void" {
                                "NULL".to_string()
                            } else {
                                format!("*({}*)self_ptr", c_ty)
                            }
                        }
                    };
                    self.output.push_str(&format!("{}({}", impl_name, self_arg));
                    for j in 0..params.len().saturating_sub(1) {
                        self.output.push_str(&format!(", a{}", j));
                    }
                    self.output.push_str(");\n}\n");
                }
            }
            self.output.push_str(&format!(
                "{}const struct pace_dyn_{}_vtable pace_dyn_vtable_{}_{}_{} = {{\n",
                linkage, trait_id.0, tag, type_id, trait_id.0
            ));
            for slot in 0..trait_sigs.len() {
                self.output.push_str(&format!(
                    "    pace_dyn_tramp_{}_{}_{}_{},\n",
                    tag, type_id, trait_id.0, slot
                ));
            }
            self.output.push_str("};\n\n");
        }

        self.output.push_str(&format!(
            "{}const void* pace_trait_vtable_lookup(int tag, uint32_t type_id, uint32_t trait_id) {{\n",
            linkage
        ));
        let mut emitted_lookups = std::collections::HashSet::new();
        for (cty, trait_id, _) in &program.trait_impls {
            let (tag, type_id) = Self::any_tag_and_id(cty);
            if !emitted_lookups.insert((tag, type_id, trait_id.0)) {
                continue;
            }
            self.output.push_str(&format!(
                "    if (tag == {} && type_id == {} && trait_id == {}) return (const void*)&pace_dyn_vtable_{}_{}_{};\n",
                tag, type_id, trait_id.0, tag, type_id, trait_id.0
            ));
        }
        self.output.push_str("    return NULL;\n}\n\n");
        self.output.push_str(&format!(
            "{}void* pace_any_to_dyn(PaceAny* a, uint32_t trait_id) {{\n\
                 if (!a) return NULL;\n\
                 const void* vt = pace_trait_vtable_lookup(a->tag, a->type_id, trait_id);\n\
                 if (!vt) return NULL;\n\
                 return pace_make_dyn_trait(pace_retain_ptr(a->data.ptr), vt);\n\
             }}\n\n",
            linkage
        ));
    }

    fn emit_pace_init_and_main(
        &mut self,
        program: &MirProgram,
        source_map: Option<&pace_span::SourceMap>,
    ) {
        // Generate pace_init for top-level code (like static initializers)
        self.current_fn_global_reads.clear();
        self.current_fn_thread_local = program
            .thread_local_locals
            .get("__main_body")
            .cloned()
            .unwrap_or_default();
        self.output.push_str("void pace_init(void) {\n");
        for (i, ty) in program.main_body.locals.iter().enumerate() {
            let c_ty = self.emit_c_type(ty);
            if c_ty != "void" {
                let def_val = self.emit_c_default_val(ty);
                self.output
                    .push_str(&format!("    {} _{} = {};\n", c_ty, i, def_val));
            }
        }
        self.output.push('\n');
        for (i, block) in program.main_body.blocks.iter().enumerate() {
            self.output.push_str(&format!("init_bb_{}:\n", i));
            self.generate_block(block, &program.main_body.locals, source_map);
            if self.output.trim_end().ends_with(':') {
                self.output.push_str("    ;\n");
            }
        }
        self.output.push_str("}\n\n");

        let uses_concurrency = program.functions.iter().any(|f| f.is_async)
            || !program.actor_defs.is_empty()
            || [
                "pace_spawn",
                "pace_actor",
                "pace_task",
                "pace_future",
                "pace_channel",
                "pace_event_loop",
                "pace_thread_pool",
                "pace_sleep",
                "pace_timer",
                "pace_await",
                "pace_yield",
                "pace_async_",
                "pace_mutex",
                "pace_rwlock",
            ]
            .iter()
            .any(|m| self.output.contains(m));

        self.output.push_str("int main(int argc, char** argv) {\n");
        self.output.push_str("    pace_set_args(argc, argv);\n");
        if uses_concurrency {
            self.output.push_str("    pace_thread_pool_init(4);\n");
            self.output.push_str("    pace_event_loop_init();\n");
        }
        self.output.push_str("    pace_init();\n");
        let main_func = program.functions.iter().find(|f| f.name == "main");
        if let Some(m) = main_func {
            if m.is_async {
                self.output
                    .push_str("    void* __main_fut = pace_main();\n");
                self.output.push_str("    pace_event_loop_run();\n");
                self.output.push_str("    pace_release(__main_fut);\n");
            } else {
                self.output.push_str("    pace_main();\n");
            }
        }
        if uses_concurrency {
            self.output.push_str("    pace_thread_pool_shutdown();\n");
        }
        self.output.push_str("    return 0;\n");
        self.output.push_str("}\n");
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
