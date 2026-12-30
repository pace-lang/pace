use super::*;

pub(super) fn escape_c_trigraphs(s: &str) -> String {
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

impl CGenerator {
    pub(super) fn compute_vtable_classes(
        program: &MirProgram,
    ) -> std::collections::HashSet<pace_hir::HirId> {
        let mut needed: std::collections::HashSet<pace_hir::HirId> =
            program.actor_defs.iter().copied().collect();
        for (&child, &parent) in &program.class_parents {
            needed.insert(child);
            needed.insert(parent);
        }
        let mut scan_body = |body: &pace_mir::MirBody| {
            for block in &body.blocks {
                for stmt in &block.statements {
                    if let pace_mir::Statement::Assign(_, pace_mir::Rvalue::VirtualCall(_, recv, _)) =
                        stmt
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

    pub(super) fn sanitize_unit_name(name: &str) -> String {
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

    pub(super) fn collect_value_deps(ty: &Ty, deps: &mut Vec<pace_hir::HirId>) {
        match ty {
            Ty::Struct(id) | Ty::Enum(id) => deps.push(*id),
            Ty::Optional(inner) => {
                Self::collect_value_deps(inner, deps);
            }
            _ => {}
        }
    }

    pub(super) fn visit_value_type(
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
    pub(super) fn toposort_value_types(program: &MirProgram) -> Vec<pace_hir::HirId> {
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

    pub(super) fn is_c_stdlib_symbol(name: &str) -> bool {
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

    pub(super) fn emit_ffi_c_type(&self, ty: &Ty) -> String {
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

    pub(super) fn collect_ffi_callbacks(&mut self, program: &MirProgram) {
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

    pub(super) fn emit_string_pool_for_bodies<'b>(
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

    pub(super) fn collect_string_literals(&mut self, program: &MirProgram) {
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

    pub(super) fn emit_val_rc_op(
        &self,
        expr: &str,
        ty: &Ty,
        is_retain: bool,
        indent: &str,
    ) -> String {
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

    pub(super) fn program_spawns_worker_threads(program: &MirProgram) -> bool {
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

    pub(super) fn compute_program_is_single_threaded(program: &MirProgram) -> bool {
        program.actor_defs.is_empty() && !Self::program_spawns_worker_threads(program)
    }
}
