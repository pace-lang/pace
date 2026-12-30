use super::*;

impl CGenerator {
    pub(in super::super) fn is_fast_primitive_print_ty(ty: &Ty) -> bool {
        if Self::is_primitive_opt(ty).is_some() {
            return true;
        }
        match ty {
            Ty::Int | Ty::Float | Ty::Bool | Ty::String => true,
            Ty::Optional(inner) => matches!(inner.as_ref(), Ty::String),
            _ => false,
        }
    }

    pub(super) fn emit_unbox_void_ptr_expr(&self, ptr_expr: &str, ty: &Ty) -> String {
        if matches!(ty, Ty::Float) {
            return format!("pace_ptr_to_float({})", ptr_expr);
        }
        let c_ty = self.emit_c_type(ty);
        if Self::is_boxed_collection_ty(ty) {
            format!("(*({}*){})", c_ty, ptr_expr)
        } else if c_ty.contains('*') {
            format!("(({}){})", c_ty, ptr_expr)
        } else {
            format!("(({})(intptr_t){})", c_ty, ptr_expr)
        }
    }

    pub(in super::super) fn emit_append_value_to_sb(
        &mut self,
        sb: &str,
        expr: &str,
        raw_ty: &Ty,
        depth: usize,
        counter: &mut usize,
    ) {
        if depth >= 4 {
            let _ = writeln!(
                &mut self.output,
                "        pace_sb_append_cstr_len({}, \"...\", 3);",
                sb
            );
            return;
        }
        let id = *counter;
        *counter += 1;

        if Self::is_primitive_opt(raw_ty).is_some()
            && let Ty::Optional(inner) = raw_ty
        {
            let c_ty = self.emit_c_type(raw_ty);
            let tmp = format!("__fmt_opt_{}", id);
            let _ = writeln!(
                &mut self.output,
                "        {{ {} {} = {}; if ({}.has_value) {{",
                c_ty, tmp, expr, tmp
            );
            self.emit_append_value_to_sb(sb, &format!("{}.value", tmp), inner, depth, counter);
            let _ = writeln!(
                &mut self.output,
                "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                sb
            );
            return;
        }

        if let Ty::Optional(inner) = raw_ty {
            if Self::is_opt_struct(raw_ty).is_some() {
                let c_ty = self.emit_c_type(raw_ty);
                let tmp = format!("__fmt_bopt_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ {} {} = {}; if ({}.has_value) {{",
                    c_ty, tmp, expr, tmp
                );
                self.emit_append_value_to_sb(sb, &format!("{}.value", tmp), inner, depth, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                    sb
                );
                return;
            }
            if Self::is_opt_enum(raw_ty).is_some() {
                let c_ty = self.emit_c_type(raw_ty);
                let tmp = format!("__fmt_bopt_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ {} {} = {}; if ({}.tag != -1) {{",
                    c_ty, tmp, expr, tmp
                );
                self.emit_append_value_to_sb(sb, &tmp, inner, depth, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                    sb
                );
                return;
            }
            if Self::is_opt_result(raw_ty) {
                let c_ty = self.emit_c_type(raw_ty);
                let tmp = format!("__fmt_bopt_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ {} {} = {}; if ({}.is_ok != -1) {{",
                    c_ty, tmp, expr, tmp
                );
                self.emit_append_value_to_sb(sb, &tmp, inner, depth, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                    sb
                );
                return;
            }
            self.emit_append_value_to_sb(sb, expr, inner, depth, counter);
            return;
        }

        match raw_ty {
            Ty::Int
            | Ty::Int8
            | Ty::Int16
            | Ty::Int32
            | Ty::Int64
            | Ty::UInt8
            | Ty::UInt16
            | Ty::UInt32
            | Ty::UInt64 => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_int({}, (long long)({}));",
                    sb, expr
                );
            }
            Ty::Float | Ty::Float32 => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_float({}, (double)({}));",
                    sb, expr
                );
            }
            Ty::Bool => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_bool({}, {});",
                    sb, expr
                );
            }
            Ty::Array(_, _) => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append({}, pace_string_new(\"<array>\"));",
                    sb
                );
            }
            Ty::Void | Ty::Never => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"()\", 2);",
                    sb
                );
            }
            Ty::String => {
                let tmp = format!("__fmt_str_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceString* {} = {}; if ({}) pace_sb_append({}, {}); else pace_sb_append_cstr_len({}, \"null\", 4); }}",
                    tmp, expr, tmp, sb, tmp, sb
                );
            }
            Ty::StringBuilder => {
                let tmp = format!("__fmt_sb_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceStringBuilder* {} = {}; if ({}) {{ struct PaceString* {}_s = pace_sb_to_string({}); pace_sb_append({}, {}_s); pace_release({}_s); }} else pace_sb_append_cstr_len({}, \"null\", 4); }}",
                    tmp, expr, tmp, tmp, tmp, sb, tmp, tmp, sb
                );
            }
            Ty::Bytes => {
                let tmp = format!("__fmt_bytes_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceBytes* {} = {}; if ({}) {{ struct PaceString* {}_s = pace_bytes_to_string({}); pace_sb_append({}, {}_s); pace_release({}_s); }} else pace_sb_append_cstr_len({}, \"null\", 4); }}",
                    tmp, expr, tmp, tmp, tmp, sb, tmp, tmp, sb
                );
            }
            Ty::Any => {
                let tmp = format!("__fmt_any_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceString* {} = pace_any_to_string({}); pace_sb_append({}, {}); pace_release({}); }}",
                    tmp, expr, sb, tmp, tmp
                );
            }
            Ty::Ptr(_) | Ty::CStr | Ty::Function(_, _) => {
                let tmp = format!("__fmt_ptr_{}", id);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ char {}[32]; int {}_len = snprintf({}, sizeof({}), \"%p\", (void*)({})); if ({}_len > 0) pace_sb_append_cstr_len({}, {}, (size_t){}_len); }}",
                    tmp, tmp, tmp, tmp, expr, tmp, sb, tmp, tmp
                );
            }
            Ty::Closure(_, _) => {
                let _ = writeln!(
                    &mut self.output,
                    "        if ({}) pace_sb_append_cstr_len({}, \"<fn>\", 4); else pace_sb_append_cstr_len({}, \"null\", 4);",
                    expr, sb, sb
                );
            }
            Ty::List(elem) => {
                let lvar = format!("__fmt_list_{}", id);
                let nvar = format!("__fmt_ln_{}", id);
                let ivar = format!("__fmt_li_{}", id);
                let elem_expr = self
                    .emit_unbox_void_ptr_expr(&format!("pace_list_get({}, {})", lvar, ivar), elem);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceList* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"[\", 1); int64_t {} = pace_list_len({}); for (int64_t {} = 0; {} < {}; {}++) {{ if ({} > 0) pace_sb_append_cstr_len({}, \", \", 2);",
                    lvar, expr, lvar, sb, sb, nvar, lvar, ivar, ivar, nvar, ivar, ivar, sb
                );
                self.emit_append_value_to_sb(sb, &elem_expr, elem, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"]\", 1); }} }}",
                    sb
                );
            }
            Ty::Map(k_ty, v_ty) => {
                let mvar = format!("__fmt_map_{}", id);
                let capvar = format!("__fmt_mcap_{}", id);
                let firstvar = format!("__fmt_mfirst_{}", id);
                let ivar = format!("__fmt_mi_{}", id);
                let k_expr = self.emit_unbox_void_ptr_expr(
                    &format!("pace_map_bucket_key({}, {})", mvar, ivar),
                    k_ty,
                );
                let v_expr = self.emit_unbox_void_ptr_expr(
                    &format!("pace_map_bucket_val({}, {})", mvar, ivar),
                    v_ty,
                );
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceMap* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"{{\", 1); int64_t {} = pace_map_capacity({}); int {} = 1; for (int64_t {} = 0; {} < {}; {}++) {{ if (!pace_map_bucket_occupied({}, {})) continue; if (!{}) pace_sb_append_cstr_len({}, \", \", 2); {} = 0;",
                    mvar,
                    expr,
                    mvar,
                    sb,
                    sb,
                    capvar,
                    mvar,
                    firstvar,
                    ivar,
                    ivar,
                    capvar,
                    ivar,
                    mvar,
                    ivar,
                    firstvar,
                    sb,
                    firstvar
                );
                self.emit_append_value_to_sb(sb, &k_expr, k_ty, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \": \", 2);",
                    sb
                );
                self.emit_append_value_to_sb(sb, &v_expr, v_ty, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"}}\", 1); }} }}",
                    sb
                );
            }
            Ty::Set(elem) => {
                let svar = format!("__fmt_set_{}", id);
                let lvar = format!("__fmt_sl_{}", id);
                let nvar = format!("__fmt_sn_{}", id);
                let ivar = format!("__fmt_si_{}", id);
                let elem_expr = self
                    .emit_unbox_void_ptr_expr(&format!("pace_list_get({}, {})", lvar, ivar), elem);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ struct PaceSet* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ struct PaceList* {} = pace_set_to_list({}); pace_sb_append_cstr_len({}, \"#{{\", 2); int64_t {} = pace_list_len({}); for (int64_t {} = 0; {} < {}; {}++) {{ if ({} > 0) pace_sb_append_cstr_len({}, \", \", 2);",
                    svar,
                    expr,
                    svar,
                    sb,
                    lvar,
                    svar,
                    sb,
                    nvar,
                    lvar,
                    ivar,
                    ivar,
                    nvar,
                    ivar,
                    ivar,
                    sb
                );
                self.emit_append_value_to_sb(sb, &elem_expr, elem, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"}}\", 1); pace_release({}); }} }}",
                    sb, lvar
                );
            }
            Ty::Result(ok_ty, err_ty) => {
                let rvar = format!("__fmt_res_{}", id);
                let ok_expr = self.emit_unbox_void_ptr_expr(&format!("{}.value", rvar), ok_ty);
                let err_expr = self.emit_unbox_void_ptr_expr(&format!("{}.error", rvar), err_ty);
                let _ = writeln!(
                    &mut self.output,
                    "        {{ PaceResult {} = {}; if ({}.is_ok) {{ pace_sb_append_cstr_len({}, \"Ok(\", 3);",
                    rvar, expr, rvar, sb
                );
                self.emit_append_value_to_sb(sb, &ok_expr, ok_ty, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \")\", 1); }} else {{ pace_sb_append_cstr_len({}, \"Err(\", 4);",
                    sb, sb
                );
                self.emit_append_value_to_sb(sb, &err_expr, err_ty, depth + 1, counter);
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \")\", 1); }} }}",
                    sb
                );
            }
            Ty::Struct(sid) => {
                if let Some(fields) = self.struct_defs.get(sid).cloned() {
                    let st_var = format!("__fmt_st_{}", id);
                    let _ = writeln!(
                        &mut self.output,
                        "        {{ struct pace_{} {} = {}; pace_sb_append_cstr_len({}, \"{{\", 1);",
                        sid.0, st_var, expr, sb
                    );
                    for (idx, field) in fields.iter().enumerate() {
                        if idx > 0 {
                            let _ = writeln!(
                                &mut self.output,
                                "        pace_sb_append_cstr_len({}, \", \", 2);",
                                sb
                            );
                        }
                        let prefix = format!("{}: ", field.name);
                        let _ = writeln!(
                            &mut self.output,
                            "        pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            prefix,
                            prefix.len()
                        );
                        let fexpr = format!("{}.{}", st_var, field.name);
                        self.emit_append_value_to_sb(sb, &fexpr, &field.ty, depth + 1, counter);
                    }
                    let _ = writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"}}\", 1); }}",
                        sb
                    );
                } else {
                    let _ = writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"<struct>\", 8);",
                        sb
                    );
                }
            }
            Ty::Class(cid) => {
                if let Some(fields) = self.class_defs.get(cid).cloned() {
                    let cl_var = format!("__fmt_cl_{}", id);
                    let _ = writeln!(
                        &mut self.output,
                        "        {{ struct pace_{}* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"{{\", 1);",
                        cid.0, cl_var, expr, cl_var, sb, sb
                    );
                    let mut printed = 0usize;
                    for field in &fields {
                        if field.name.starts_with("__") {
                            continue;
                        }
                        if printed > 0 {
                            let _ = writeln!(
                                &mut self.output,
                                "        pace_sb_append_cstr_len({}, \", \", 2);",
                                sb
                            );
                        }
                        printed += 1;
                        let prefix = format!("{}: ", field.name);
                        let _ = writeln!(
                            &mut self.output,
                            "        pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            prefix,
                            prefix.len()
                        );
                        let fexpr = format!("{}->{}", cl_var, field.name);
                        self.emit_append_value_to_sb(sb, &fexpr, &field.ty, depth + 1, counter);
                    }
                    let _ = writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"}}\", 1); }} }}",
                        sb
                    );
                } else {
                    let _ = writeln!(
                        &mut self.output,
                        "        if ({}) pace_sb_append_cstr_len({}, \"<class>\", 7); else pace_sb_append_cstr_len({}, \"null\", 4);",
                        expr, sb, sb
                    );
                }
            }
            Ty::Actor(_) => {
                let _ = writeln!(
                    &mut self.output,
                    "        if ({}) pace_sb_append_cstr_len({}, \"<actor>\", 7); else pace_sb_append_cstr_len({}, \"null\", 4);",
                    expr, sb, sb
                );
            }
            Ty::DynTrait(_) => {
                let _ = writeln!(
                    &mut self.output,
                    "        if ({}) pace_sb_append_cstr_len({}, \"<dyn>\", 5); else pace_sb_append_cstr_len({}, \"null\", 4);",
                    expr, sb, sb
                );
            }
            Ty::Enum(eid) => {
                if let Some(variants) = self.enum_defs.get(eid).cloned() {
                    let en_var = format!("__fmt_en_{}", id);
                    let _ = writeln!(
                        &mut self.output,
                        "        {{ struct pace_{} {} = {}; switch ({}.tag) {{",
                        eid.0, en_var, expr, en_var
                    );
                    for (tag, (v_name, v_fields)) in variants.iter().enumerate() {
                        let _ = writeln!(&mut self.output, "        case {}: {{", tag);
                        let _ = writeln!(
                            &mut self.output,
                            "            pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            v_name,
                            v_name.len()
                        );
                        if let Some(fields) = v_fields {
                            let _ = writeln!(
                                &mut self.output,
                                "            pace_sb_append_cstr_len({}, \"(\", 1);",
                                sb
                            );
                            for (idx, (fname, fty)) in fields.iter().enumerate() {
                                if idx > 0 {
                                    let _ = writeln!(
                                        &mut self.output,
                                        "            pace_sb_append_cstr_len({}, \", \", 2);",
                                        sb
                                    );
                                }
                                let fexpr = format!("{}.payload.{}.{}", en_var, v_name, fname);
                                self.emit_append_value_to_sb(sb, &fexpr, fty, depth + 1, counter);
                            }
                            let _ = writeln!(
                                &mut self.output,
                                "            pace_sb_append_cstr_len({}, \")\", 1);",
                                sb
                            );
                        }
                        let _ = writeln!(&mut self.output, "            break; }}");
                    }
                    let _ = writeln!(
                        &mut self.output,
                        "        default: pace_sb_append_cstr_len({}, \"<enum>\", 6); break; }} }}",
                        sb
                    );
                } else {
                    let _ = writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"<enum>\", 6);",
                        sb
                    );
                }
            }
            Ty::Future(_) => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"<future>\", 8);",
                    sb
                );
            }
            Ty::Weak(_) => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"<weak>\", 6);",
                    sb
                );
            }
            Ty::Optional(_) => {
                let _ = writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"<optional>\", 10);",
                    sb
                );
            }
        }
    }
}
