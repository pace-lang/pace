use super::*;

impl CGenerator {
    pub(super) fn emit_extern_headers(&mut self, program: &MirProgram) {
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

    pub(super) fn push_c_include(out: &mut String, header: &str) {
        let h = header.trim();
        if h.starts_with('<') && h.ends_with('>') {
            let _ = writeln!(out, "#include {}", h);
        } else if h.starts_with("./") || h.starts_with("../") {
            let _ = writeln!(out, "#include \"{}\"", h);
        } else {
            let _ = writeln!(out, "#include <{}>", h);
        }
    }

    pub(super) fn emit_preamble_headers(&mut self) {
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

    pub(super) fn emit_runtime_helpers_and_types(&mut self, program: &MirProgram) {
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

    pub(super) fn emit_global_var_decls(&mut self, program: &MirProgram, is_extern: bool) {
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

    pub(super) fn emit_extern_decls_only(&mut self, program: &MirProgram) {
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

    pub(super) fn emit_fn_proto(&mut self, func: &pace_mir::MirFunction) {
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

    pub(super) fn emit_extern_and_fn_decls(&mut self, program: &MirProgram) {
        self.emit_extern_decls_only(program);
        for func in &program.functions {
            self.emit_fn_proto(func);
        }
        self.output.push('\n');
    }

    pub(super) fn emit_class_deinits_and_vtables(&mut self, program: &MirProgram) {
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

    pub(super) fn emit_dyn_trait_runtime(&mut self, program: &MirProgram, is_static: bool) {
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

    pub(super) fn emit_pace_init_and_main(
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

}
