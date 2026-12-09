use pace_ast::BinaryOp;
use pace_mir::{Constant, Rvalue};
use pace_ty::Ty;
use std::fmt::Write;

use super::super::CGenerator;

impl CGenerator {
    pub(super) fn generate_rvalue(&mut self, rvalue: &Rvalue, locals: &[Ty], dest_ty: Option<&Ty>) {
        match rvalue {
            Rvalue::Use(local) => write!(&mut self.output, "_{}", local.0).unwrap(),
            Rvalue::UnaryOp(op, local) => match op {
                pace_ast::UnaryOp::Neg => write!(&mut self.output, "-_{}", local.0).unwrap(),
                pace_ast::UnaryOp::Not => write!(&mut self.output, "!_{}", local.0).unwrap(),
            },
            Rvalue::Constant(Constant::Int(val)) => {
                write!(&mut self.output, "{}", format_c_int_literal(val)).unwrap()
            }
            Rvalue::Constant(Constant::Float(val)) => {
                write!(&mut self.output, "{}", val.replace('_', "")).unwrap()
            }
            Rvalue::Constant(Constant::Bool(val)) => {
                write!(&mut self.output, "{}", if *val { "1" } else { "0" }).unwrap()
            }
            Rvalue::Constant(Constant::String(val)) => {
                let unquoted = val
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(val);
                if let Some(&idx) = self.string_pool.get(unquoted) {
                    write!(&mut self.output, "(&__pace_str_lit_{}.str)", idx).unwrap();
                } else {
                    write!(&mut self.output, "pace_string_new(\"{}\")", unquoted).unwrap();
                }
            }
            Rvalue::BinaryOp(op, lhs, rhs) => {
                if matches!(op, BinaryOp::NullCoalesce) {
                    if Self::is_primitive_opt(&locals[lhs.0 as usize]).is_some() {
                        if Self::is_primitive_opt(&locals[rhs.0 as usize]).is_some() {
                            write!(
                                &mut self.output,
                                "(_{}.has_value ? _{} : _{})",
                                lhs.0, lhs.0, rhs.0
                            )
                            .unwrap();
                        } else {
                            write!(
                                &mut self.output,
                                "(_{}.has_value ? _{}.value : _{})",
                                lhs.0, lhs.0, rhs.0
                            )
                            .unwrap();
                        }
                    } else if matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                        && Self::is_boxed_collection_ty(&locals[rhs.0 as usize])
                    {
                        write!(
                            &mut self.output,
                            "(_{} != NULL ? *_{} : _{})",
                            lhs.0, lhs.0, rhs.0
                        )
                        .unwrap();
                    } else {
                        write!(
                            &mut self.output,
                            "_{} != 0 ? _{} : _{}",
                            lhs.0, lhs.0, rhs.0
                        )
                        .unwrap();
                    }
                } else if matches!(op, BinaryOp::And) {
                    write!(&mut self.output, "_{} && _{}", lhs.0, rhs.0).unwrap();
                } else if matches!(op, BinaryOp::Or) {
                    write!(&mut self.output, "_{} || _{}", lhs.0, rhs.0).unwrap();
                } else {
                    let is_string = matches!(locals[lhs.0 as usize], Ty::String)
                        || matches!(locals[rhs.0 as usize], Ty::String)
                        || matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if matches!(inner.as_ref(), Ty::String))
                        || matches!(&locals[rhs.0 as usize], Ty::Optional(inner) if matches!(inner.as_ref(), Ty::String));
                    let is_float = matches!(locals[lhs.0 as usize], Ty::Float)
                        || matches!(locals[rhs.0 as usize], Ty::Float);
                    let lhs_opt = Self::is_primitive_opt(&locals[lhs.0 as usize]).is_some();
                    let rhs_opt = Self::is_primitive_opt(&locals[rhs.0 as usize]).is_some();
                    let lhs_null = matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if **inner == Ty::Void);
                    let rhs_null = matches!(&locals[rhs.0 as usize], Ty::Optional(inner) if **inner == Ty::Void);
                    let is_any_eq = matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && (matches!(locals[lhs.0 as usize], Ty::Any)
                            || matches!(locals[rhs.0 as usize], Ty::Any)
                            || matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if **inner == Ty::Any)
                            || matches!(&locals[rhs.0 as usize], Ty::Optional(inner) if **inner == Ty::Any));

                    if is_any_eq {
                        if matches!(op, BinaryOp::NotEq) {
                            write!(&mut self.output, "!pace_any_eq(_{}, _{})", lhs.0, rhs.0).unwrap();
                        } else {
                            write!(&mut self.output, "pace_any_eq(_{}, _{})", lhs.0, rhs.0).unwrap();
                        }
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq) && (lhs_opt || rhs_opt) {
                        let is_eq = matches!(op, BinaryOp::EqEq);
                        if lhs_opt && rhs_null {
                            write!(&mut self.output, "(_{}.has_value {} 0)", lhs.0, if is_eq { "==" } else { "!=" }).unwrap();
                        } else if rhs_opt && lhs_null {
                            write!(&mut self.output, "(_{}.has_value {} 0)", rhs.0, if is_eq { "==" } else { "!=" }).unwrap();
                        } else if lhs_opt && rhs_opt {
                            if is_eq {
                                write!(&mut self.output, "(_{}.has_value == _{}.has_value && (!_{}.has_value || _{}.value == _{}.value))", lhs.0, rhs.0, lhs.0, lhs.0, rhs.0).unwrap();
                            } else {
                                write!(&mut self.output, "(_{}.has_value != _{}.has_value || (_{}.has_value && _{}.value != _{}.value))", lhs.0, rhs.0, lhs.0, lhs.0, rhs.0).unwrap();
                            }
                        } else if lhs_opt {
                            if is_eq {
                                write!(&mut self.output, "(_{}.has_value && _{}.value == _{})", lhs.0, lhs.0, rhs.0).unwrap();
                            } else {
                                write!(&mut self.output, "(!_{}.has_value || _{}.value != _{})", lhs.0, lhs.0, rhs.0).unwrap();
                            }
                        } else if is_eq {
                            write!(&mut self.output, "(_{}.has_value && _{} == _{}.value)", rhs.0, lhs.0, rhs.0).unwrap();
                        } else {
                            write!(&mut self.output, "(!_{}.has_value || _{} != _{}.value)", rhs.0, lhs.0, rhs.0).unwrap();
                        }
                    } else if is_string && matches!(op, BinaryOp::EqEq) {
                        write!(&mut self.output, "pace_string_equals(_{}, _{})", lhs.0, rhs.0).unwrap();
                    } else if is_string && matches!(op, BinaryOp::NotEq) {
                        write!(&mut self.output, "!pace_string_equals(_{}, _{})", lhs.0, rhs.0).unwrap();
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && matches!(&locals[lhs.0 as usize], Ty::Struct(_) | Ty::Enum(_))
                    {
                        let neg = if matches!(op, BinaryOp::NotEq) { "!" } else { "" };
                        match &locals[lhs.0 as usize] {
                            Ty::Struct(id) => {
                                write!(&mut self.output, "{}pace_eq_struct_{}(_{}, _{})", neg, id.0, lhs.0, rhs.0).unwrap();
                            }
                            Ty::Enum(id) => {
                                write!(&mut self.output, "{}pace_eq_enum_{}(_{}, _{})", neg, id.0, lhs.0, rhs.0).unwrap();
                            }
                            _ => unreachable!(),
                        }
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                        && matches!(&locals[rhs.0 as usize], Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                    {
                        let eq_expr = self.emit_value_eq_expr(
                            &locals[lhs.0 as usize],
                            &format!("_{}", lhs.0),
                            &format!("_{}", rhs.0),
                        );
                        if matches!(op, BinaryOp::NotEq) {
                            write!(&mut self.output, "!({})", eq_expr).unwrap();
                        } else {
                            write!(&mut self.output, "{}", eq_expr).unwrap();
                        }
                    } else if is_float && matches!(op, BinaryOp::Mod) {
                        write!(&mut self.output, "fmod(_{}, _{})", lhs.0, rhs.0).unwrap();
                    } else if !is_float && matches!(op, BinaryOp::Div) {
                        write!(&mut self.output, "pace_int_div(_{}, _{})", lhs.0, rhs.0).unwrap();
                    } else if !is_float && matches!(op, BinaryOp::Mod) {
                        write!(&mut self.output, "pace_int_mod(_{}, _{})", lhs.0, rhs.0).unwrap();
                    } else if matches!(op, BinaryOp::Shl) {
                        write!(
                            &mut self.output,
                            "(long long)((unsigned long long)_{} << (_{} & 63))",
                            lhs.0, rhs.0
                        )
                        .unwrap();
                    } else if matches!(op, BinaryOp::Shr) {
                        write!(
                            &mut self.output,
                            "(_{} >> (_{} & 63))",
                            lhs.0, rhs.0
                        )
                        .unwrap();
                    } else {
                        let op_str = match op {
                            BinaryOp::Add => "+",
                            BinaryOp::Sub => "-",
                            BinaryOp::Mul => "*",
                            BinaryOp::Div => "/",
                            BinaryOp::Mod => "%",
                            BinaryOp::BitAnd => "&",
                            BinaryOp::BitOr => "|",
                            BinaryOp::BitXor => "^",
                            BinaryOp::EqEq => "==",
                            BinaryOp::NotEq => "!=",
                            BinaryOp::Gt => ">",
                            BinaryOp::Lt => "<",
                            BinaryOp::GtEq => ">=",
                            BinaryOp::LtEq => "<=",
                            _ => unreachable!(),
                        };
                        write!(&mut self.output, "_{} {} _{}", lhs.0, op_str, rhs.0).unwrap();
                    }
                }
            }
            Rvalue::OptionalFieldAccess(obj, field) => {
                let obj_ty = &locals[obj.0 as usize];
                let access = if matches!(obj_ty, Ty::Class(_) | Ty::Optional(_)) {
                    format!("_{}->{}", obj.0, field)
                } else {
                    format!("_{}.{}", obj.0, field)
                };
                if let Some(dty) = dest_ty {
                    if let Some(opt_name) = Self::is_primitive_opt(dty) {
                        write!(
                            &mut self.output,
                            "(_{} != NULL ? ({}){{1, {}}} : ({}){{0, 0}})",
                            obj.0, opt_name, access, opt_name
                        )
                        .unwrap();
                        return;
                    }
                    if let Ty::Optional(inner) = dty
                        && Self::is_boxed_collection_ty(inner) {
                            let c_fty = self.emit_c_type(inner);
                            write!(
                                &mut self.output,
                                "(_{} != NULL ? ({}*)memcpy(pace_alloc(sizeof({}), NULL), &({}), sizeof({})) : NULL)",
                                obj.0, c_fty, c_fty, access, c_fty
                            )
                            .unwrap();
                            return;
                        }
                }
                write!(&mut self.output, "(_{} != NULL ? {} : NULL)", obj.0, access).unwrap();
            }
            Rvalue::Call(callee, args) => {
                let callee_ty = &locals[callee.0 as usize];
                if let Ty::Closure(params, ret) = callee_ty {
                    let mut fn_ptr = format!("(({} (*)(void*", self.emit_c_type(ret));
                    for p in params {
                        fn_ptr.push_str(", ");
                        fn_ptr.push_str(&self.emit_c_type(p));
                    }
                    fn_ptr.push_str("))");
                    write!(&mut self.output, "{}_{}->func)(_{}->env", fn_ptr, callee.0, callee.0).unwrap();
                    if !args.is_empty() {
                        self.output.push_str(", ");
                    }
                } else if let Ty::Function(params, ret) = callee_ty {
                    let mut fn_ptr = format!("(({} (*)(", self.emit_c_type(ret));
                    if params.is_empty() {
                        fn_ptr.push_str("void");
                    } else {
                        fn_ptr.push_str(&params.iter().map(|p| self.emit_c_type(p)).collect::<Vec<_>>().join(", "));
                    }
                    fn_ptr.push_str("))");
                    write!(&mut self.output, "{}_{})(", fn_ptr, callee.0).unwrap();
                } else {
                    write!(&mut self.output, "_{}(", callee.0).unwrap();
                }
                
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.output.push_str(", ");
                    }
                    write!(&mut self.output, "_{}", arg.0).unwrap();
                }
                self.output.push(')');
            }
            Rvalue::BuiltinCall(name, args) => {
                if matches!(
                    name.as_str(),
                    "pace_list_contains_opt_int"
                        | "pace_list_contains_opt_float"
                        | "pace_list_index_of_opt_int"
                        | "pace_list_index_of_opt_float"
                ) && args.len() == 2
                {
                    write!(
                        &mut self.output,
                        "{}(_{}, _{}.has_value, _{}.value)",
                        name, args[0].0, args[1].0, args[1].0
                    )
                    .unwrap();
                    return;
                } else if name == "pace_await_fiber" {
                    write!(&mut self.output, "pace_await_fiber((void*)_{})", args[0].0).unwrap();
                    return;
                } else if name == "sleep" {
                    write!(&mut self.output, "pace_sleep(_{})", args[0].0).unwrap();
                    return;
                } else if name == "pace_list_push" {
                    let val_ty = &locals[args[1].0 as usize];
                    let val_cast = self.emit_box_for_collection(args[1], val_ty);
                    let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "pace_list_push_take"
                    } else {
                        "pace_list_push"
                    };
                    write!(&mut self.output, "{}(_{}, {})", fn_name, args[0].0, val_cast).unwrap();
                    return;
                } else if name == "pace_list_insert" {
                    let val_ty = &locals[args[2].0 as usize];
                    let val_cast = self.emit_box_for_collection(args[2], val_ty);
                    let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "pace_list_insert_take"
                    } else {
                        "pace_list_insert"
                    };
                    write!(
                        &mut self.output,
                        "{}(_{}, _{}, {})",
                        fn_name, args[0].0, args[1].0, val_cast
                    )
                    .unwrap();
                    return;
                } else if name == "pace_list_pop" {
                    write!(&mut self.output, "pace_list_pop(_{})", args[0].0).unwrap();
                    return;
                } else if name == "ok" {
                    if args.is_empty() {
                        self.output.push_str("(PaceResult){1, NULL, NULL}");
                    } else {
                        let boxed = self.emit_box_for_result(args[0], &locals[args[0].0 as usize]);
                        write!(&mut self.output, "(PaceResult){{1, {}, NULL}}", boxed).unwrap();
                    }
                    return;
                } else if name == "error" {
                    let boxed = self.emit_box_for_result(args[0], &locals[args[0].0 as usize]);
                    write!(&mut self.output, "(PaceResult){{0, NULL, {}}}", boxed).unwrap();
                    return;
                } else if name == "assert" {
                    if args.len() == 1 {
                        write!(&mut self.output, "pace_assert(_{}, NULL)", args[0].0).unwrap();
                    } else {
                        write!(&mut self.output, "pace_assert(_{}, _{})", args[0].0, args[1].0).unwrap();
                    }
                    return;
                } else if name == "panic" {
                    write!(&mut self.output, "pace_panic_str(_{})", args[0].0).unwrap();
                    return;
                }

                if (name == "print" || name == "println") && args.len() == 1
                    && Self::is_primitive_opt(&locals[args[0].0 as usize]).is_some() {
                        let suffix = if name == "print" { "_raw" } else { "" };
                        let base_fn = match &locals[args[0].0 as usize] {
                            Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Float) => "pace_print_float",
                            Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Bool) => "pace_print_bool",
                            _ => "pace_print_int",
                        };
                        write!(
                            &mut self.output,
                            "if (_{}.has_value) {{ {}{}(_{}.value); }} else {{ pace_print_string{}(NULL); }}",
                            args[0].0, base_fn, suffix, args[0].0, suffix
                        )
                        .unwrap();
                        return;
                    }

                let c_name = if name == "print" || name == "println" {
                    let is_raw = name == "print";
                    if let Some(arg) = args.first() {
                        let mut ty = &locals[arg.0 as usize];
                        if let Ty::Optional(inner) = ty {
                            ty = inner;
                        }
                        if matches!(ty, Ty::String) {
                            if is_raw { "pace_print_string_raw" } else { "pace_print_string" }
                        } else if matches!(ty, Ty::Float) {
                            if is_raw { "pace_print_float_raw" } else { "pace_print_float" }
                        } else if matches!(ty, Ty::Bool) {
                            if is_raw { "pace_print_bool_raw" } else { "pace_print_bool" }
                        } else if is_raw {
                            "pace_print_int_raw"
                        } else {
                            "pace_print_int"
                        }
                    } else {
                        "pace_println"
                    }
                } else {
                    name.as_str()
                };
                write!(&mut self.output, "{}(", c_name).unwrap();
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.output.push_str(", ");
                    }
                    if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                        write!(&mut self.output, "(void*)_{}", arg.0).unwrap();
                    } else {
                        write!(&mut self.output, "_{}", arg.0).unwrap();
                    }
                }
                self.output.push(')');
            }
            Rvalue::GlobalCall(name, args) => {
                if let Some(ext) = self.extern_fns.get(name).cloned() {
                    let returns_str = ext.return_type == Ty::String;
                    if returns_str {
                        write!(&mut self.output, "pace_ffi_cstr_to_pace(").unwrap();
                    }
                    write!(&mut self.output, "{}(", ext.c_name).unwrap();
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            write!(&mut self.output, ", ").unwrap();
                        }
                        if ext.params.get(i) == Some(&Ty::String) {
                            write!(&mut self.output, "pace_ffi_pace_to_cstr(_{})", arg.0).unwrap();
                        } else if let Some(
                            p_ty @ (Ty::Closure(_, _) | Ty::Function(_, _)),
                        ) = ext.params.get(i)
                        {
                            let sig_key = self.emit_ffi_c_type(p_ty);
                            if let Some(fn_name) = self.current_fn_global_reads.get(arg)
                                && let Some(cb_name) =
                                    self.ffi_callback_trampolines.get(&(fn_name.clone(), sig_key))
                            {
                                write!(&mut self.output, "{}", cb_name).unwrap();
                            } else {
                                write!(&mut self.output, "_{}", arg.0).unwrap();
                            }
                        } else if ext.params.get(i) == Some(&Ty::Bool) {
                            write!(&mut self.output, "(bool)(_{} != 0)", arg.0).unwrap();
                        } else if ext.params.get(i) == Some(&Ty::Int) {
                            write!(&mut self.output, "(int64_t)_{}", arg.0).unwrap();
                        } else if self.emit_c_type(&locals[arg.0 as usize]).contains('*') {
                            write!(&mut self.output, "(void*)_{}", arg.0).unwrap();
                        } else {
                            write!(&mut self.output, "_{}", arg.0).unwrap();
                        }
                    }
                    write!(&mut self.output, ")").unwrap();
                    if returns_str {
                        write!(&mut self.output, ")").unwrap();
                    }
                } else {
                    write!(&mut self.output, "{}(", name).unwrap();
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            write!(&mut self.output, ", ").unwrap();
                        }
                        if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                            write!(&mut self.output, "(void*)_{}", arg.0).unwrap();
                        } else {
                            write!(&mut self.output, "_{}", arg.0).unwrap();
                        }
                    }
                    write!(&mut self.output, ")").unwrap();
                }
            }
            Rvalue::VirtualCall(idx, obj_local, args) => {
                write!(
                    &mut self.output,
                    "_{}->vtable->m{}((void*)_{}",
                    obj_local.0, idx, obj_local.0
                )
                .unwrap();
                for arg in args {
                    if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                        write!(&mut self.output, ", (void*)_{}", arg.0).unwrap();
                    } else {
                        write!(&mut self.output, ", _{}", arg.0).unwrap();
                    }
                }
                write!(&mut self.output, ")").unwrap();
            }
            Rvalue::GlobalRead(name) => {
                write!(&mut self.output, "{}", name).unwrap();
            }
            Rvalue::FieldAccess(obj, field) => {
                let is_ptr = matches!(
                    locals[obj.0 as usize],
                    Ty::Class(_) | Ty::Actor(_) | Ty::Optional(_)
                );
                if is_ptr {
                    write!(&mut self.output, "_{}->{}", obj.0, field).unwrap();
                } else {
                    write!(&mut self.output, "_{}.{}", obj.0, field).unwrap();
                }
            }
            Rvalue::Instantiate(ty, fields) => match ty {
                Ty::Struct(id) => {
                    write!(&mut self.output, "(struct pace_{}){{ ", id.0).unwrap();
                    if fields.is_empty() {
                        self.output.push('0');
                    } else {
                        for (i, arg) in fields.iter().enumerate() {
                            if i > 0 {
                                self.output.push_str(", ");
                            }
                            write!(&mut self.output, "_{}", arg.0).unwrap();
                        }
                    }
                    self.output.push_str(" }");
                }
                Ty::Class(id) | Ty::Actor(id) => {
                    let is_actor = matches!(ty, Ty::Actor(_));
                    write!(&mut self.output, "memcpy(pace_alloc(sizeof(struct pace_{}), pace_{}_deinit), &(struct pace_{}){{ &pace_{}_vtable_inst", id.0, id.0, id.0, id.0).unwrap();
                    if is_actor {
                        write!(&mut self.output, ", PTHREAD_MUTEX_INITIALIZER, NULL, NULL, 0").unwrap();
                    }
                    if !fields.is_empty() {
                        for arg in fields {
                            write!(&mut self.output, ", _{}", arg.0).unwrap();
                        }
                    }
                    write!(&mut self.output, " }}, sizeof(struct pace_{}))", id.0).unwrap();
                }
                _ => {
                    eprintln!("ICE: Instantiating non-struct/class");
                }
            },
            Rvalue::StackInstantiate(ty, fields) => {
                if let Ty::Class(id) = ty {
                    write!(&mut self.output, "&(struct pace_{}){{ &pace_{}_vtable_inst", id.0, id.0).unwrap();
                    for arg in fields {
                        write!(&mut self.output, ", _{}", arg.0).unwrap();
                    }
                    self.output.push_str(" }");
                } else {
                    self.output.push_str("NULL");
                }
            }
            Rvalue::EnumTag(local) => write!(&mut self.output, "_{}.tag", local.0).unwrap(),
            Rvalue::EnumFieldAccess(obj, variant_name, field_name) => write!(
                &mut self.output,
                "_{}.payload.{}.{}",
                obj.0, variant_name, field_name
            )
            .unwrap(),
            Rvalue::InstantiateEnum(id, variant_name, fields) => {
                let mut tag = 0;
                let variants = self.enum_defs.get(id).unwrap();
                for (i, (v_name, _)) in variants.iter().enumerate() {
                    if v_name == variant_name {
                        tag = i;
                        break;
                    }
                }

                let mut has_fields = false;
                for (v_name, v_fields) in variants {
                    if v_name == variant_name && v_fields.is_some() {
                        has_fields = true;
                        break;
                    }
                }

                if has_fields {
                    write!(
                        &mut self.output,
                        "(struct pace_{}){{ .tag = {}, .payload = {{ .{} = {{ ",
                        id.0, tag, variant_name
                    )
                    .unwrap();
                    if fields.is_empty() {
                        self.output.push('0');
                    } else {
                        for (i, arg) in fields.iter().enumerate() {
                            if i > 0 {
                                self.output.push_str(", ");
                            }
                            write!(&mut self.output, "_{}", arg.0).unwrap();
                        }
                    }
                    self.output.push_str(" } } }");
                } else {
                    write!(
                        &mut self.output,
                        "(struct pace_{}){{ .tag = {} }}",
                        id.0, tag
                    )
                    .unwrap();
                }
            }
            Rvalue::MakeClosure(func_name, captured_locals) => {
                let env_struct_name = format!("__Env_{}", func_name);
                self.output.push_str("(PaceClosure*)memcpy(pace_alloc(sizeof(PaceClosure), pace_closure_deinit), &(PaceClosure){");
                if captured_locals.is_empty() {
                    write!(&mut self.output, " .func = (void*){}, .env = NULL }}, sizeof(PaceClosure))", func_name).unwrap();
                } else {
                    let env_dtor = if self.closure_env_deinits.contains(func_name) {
                        format!("__Env_{}_deinit", func_name)
                    } else {
                        "NULL".to_string()
                    };
                    write!(&mut self.output, " .func = (void*){}, .env = memcpy(pace_alloc(sizeof(struct {}), {}), &(struct {}){{ ", func_name, env_struct_name, env_dtor, env_struct_name).unwrap();
                    for (i, arg) in captured_locals.iter().enumerate() {
                        if i > 0 {
                            self.output.push_str(", ");
                        }
                        write!(&mut self.output, "_{}", arg.0).unwrap();
                    }
                    write!(&mut self.output, " }}, sizeof(struct {})) }}, sizeof(PaceClosure))", env_struct_name).unwrap();
                }
            }
            Rvalue::ListNew(elem_ty, cap_local) => {
                let is_ref = matches!(elem_ty, Ty::Class(_) | Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::StringBuilder | Ty::Any | Ty::Closure(_, _))
                    || Self::is_freshly_boxed_in_collection(elem_ty)
                    || matches!(elem_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref { "(void (*)(void*))pace_release" } else { "NULL" };
                write!(&mut self.output, "pace_list_new(_{}, {})", cap_local.0, dtor).unwrap();
            }
            Rvalue::ListGet(list_local, idx_local) => {
                write!(&mut self.output, "pace_list_get(_{}, _{})", list_local.0, idx_local.0).unwrap();
            }
            Rvalue::ListSet(list_local, idx_local, val_local) => {
                let val_ty = &locals[val_local.0 as usize];
                let val_cast = self.emit_box_for_collection(*val_local, val_ty);
                let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                    "pace_list_set_take"
                } else {
                    "pace_list_set"
                };
                write!(&mut self.output, "{}(_{}, _{}, {})", fn_name, list_local.0, idx_local.0, val_cast).unwrap();
            }
            Rvalue::MapNew(k_ty, v_ty) => {
                let key_kind = match k_ty {
                    Ty::String => "1",
                    Ty::Float => "2",
                    _ => "0",
                };
                let is_ref = matches!(v_ty, Ty::Class(_) | Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::StringBuilder | Ty::Any | Ty::Closure(_, _))
                    || Self::is_freshly_boxed_in_collection(v_ty)
                    || matches!(v_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref { "(void (*)(void*))pace_release" } else { "NULL" };
                write!(&mut self.output, "pace_map_new(16, {}, {})", key_kind, dtor).unwrap();
            }
            Rvalue::MapNewWithCap(k_ty, v_ty, cap_local) => {
                let key_kind = match k_ty {
                    Ty::String => "1",
                    Ty::Float => "2",
                    _ => "0",
                };
                let is_ref = matches!(v_ty, Ty::Class(_) | Ty::String | Ty::List(_) | Ty::Map(_, _) | Ty::Set(_) | Ty::StringBuilder | Ty::Any | Ty::Closure(_, _))
                    || Self::is_freshly_boxed_in_collection(v_ty)
                    || matches!(v_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref { "(void (*)(void*))pace_release" } else { "NULL" };
                write!(
                    &mut self.output,
                    "pace_map_new(_{}, {}, {})",
                    cap_local.0, key_kind, dtor
                )
                .unwrap();
            }
            Rvalue::SetNew(elem_ty) => {
                let key_kind = match elem_ty {
                    Ty::String => "1",
                    Ty::Float => "2",
                    _ => "0",
                };
                write!(&mut self.output, "pace_set_new(16, {})", key_kind).unwrap();
            }
            Rvalue::MapGet(map_local, key_local) => {
                let key_suffix = match &locals[key_local.0 as usize] {
                    Ty::String => "str",
                    Ty::Float => "float",
                    _ => "int",
                };
                write!(&mut self.output, "pace_map_get_{}(_{}, _{}, NULL)", key_suffix, map_local.0, key_local.0).unwrap();
            }
            Rvalue::MapSet(map_local, key_local, val_local) => {
                let key_ty = &locals[key_local.0 as usize];
                let val_ty = &locals[val_local.0 as usize];
                let val_cast = self.emit_box_for_collection(*val_local, val_ty);
                let key_suffix = match key_ty {
                    Ty::String => "str",
                    Ty::Float => "float",
                    _ => "int",
                };
                let take_suffix = if Self::is_freshly_boxed_in_collection(val_ty) {
                    "_take"
                } else {
                    ""
                };
                write!(
                    &mut self.output,
                    "pace_map_set_{}{}(_{}, _{}, {})",
                    key_suffix, take_suffix, map_local.0, key_local.0, val_cast
                )
                .unwrap();
            }
            Rvalue::ResultIsOk(res) => {
                write!(&mut self.output, "_{}.is_ok", res.0).unwrap();
            }
            Rvalue::ResultOk(res) => {
                write!(&mut self.output, "_{}.value", res.0).unwrap();
            }
            Rvalue::ResultErr(res) => {
                write!(&mut self.output, "_{}.error", res.0).unwrap();
            }
            Rvalue::ResultPropagateErr(res) => {
                write!(&mut self.output, "(PaceResult){{0, NULL, _{}.error}}", res.0).unwrap();
            }
            Rvalue::OptionIsSome(opt) => {
                if Self::is_primitive_opt(&locals[opt.0 as usize]).is_some() {
                    write!(&mut self.output, "_{}.has_value", opt.0).unwrap();
                } else {
                    write!(&mut self.output, "(_{} != NULL)", opt.0).unwrap();
                }
            }
            Rvalue::BoxNew(src) => {
                let src_ty = &locals[src.0 as usize];
                let c_ty = self.emit_c_type(src_ty);
                let dtor = if Self::is_class_deinit_release_ty(src_ty) {
                    "pace_box_rc_deinit"
                } else {
                    "NULL"
                };
                write!(
                    &mut self.output,
                    "memcpy(pace_alloc(sizeof({}), {}), &_{}, sizeof({}))",
                    c_ty, dtor, src.0, c_ty
                )
                .unwrap();
            }
            Rvalue::BoxGet(cell, ty) => {
                let c_ty = self.emit_c_type(ty);
                write!(&mut self.output, "*({}*)_{}", c_ty, cell.0).unwrap();
            }
            Rvalue::BoxAny(src) => {
                let src_ty = &locals[src.0 as usize];
                match src_ty {
                    Ty::Void | Ty::Never => write!(&mut self.output, "pace_any_from_unit()").unwrap(),
                    Ty::Int => write!(&mut self.output, "pace_any_from_int(_{})", src.0).unwrap(),
                    Ty::Float => write!(&mut self.output, "pace_any_from_float(_{})", src.0).unwrap(),
                    Ty::Bool => write!(&mut self.output, "pace_any_from_bool(_{})", src.0).unwrap(),
                    Ty::Struct(id) => {
                        write!(
                            &mut self.output,
                            "pace_any_from_boxed(PACE_ANY_STRUCT, {}, pace_struct_{}_box_alloc(_{}))",
                            id.0, id.0, src.0
                        )
                        .unwrap();
                    }
                    Ty::Enum(id) => {
                        write!(
                            &mut self.output,
                            "pace_any_from_boxed(PACE_ANY_ENUM, {}, pace_enum_{}_box_alloc(_{}))",
                            id.0, id.0, src.0
                        )
                        .unwrap();
                    }
                    Ty::Optional(inner) => match inner.as_ref() {
                        Ty::Void | Ty::Any => {
                            write!(&mut self.output, "((struct PaceAny*)NULL)").unwrap();
                        }
                        Ty::Int => {
                            write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_int(_{}.value) : NULL)",
                                src.0, src.0
                            )
                            .unwrap();
                        }
                        Ty::Float => {
                            write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_float(_{}.value) : NULL)",
                                src.0, src.0
                            )
                            .unwrap();
                        }
                        Ty::Bool => {
                            write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_bool(_{}.value) : NULL)",
                                src.0, src.0
                            )
                            .unwrap();
                        }
                        Ty::Struct(id) => {
                            write!(
                                &mut self.output,
                                "(_{} ? pace_any_from_boxed(PACE_ANY_STRUCT, {}, pace_struct_{}_box_alloc(*_{})) : NULL)",
                                src.0, id.0, id.0, src.0
                            )
                            .unwrap();
                        }
                        Ty::Enum(id) => {
                            write!(
                                &mut self.output,
                                "(_{} ? pace_any_from_boxed(PACE_ANY_ENUM, {}, pace_enum_{}_box_alloc(*_{})) : NULL)",
                                src.0, id.0, id.0, src.0
                            )
                            .unwrap();
                        }
                        other => {
                            let (tag, type_id) = Self::any_tag_and_id(other);
                            write!(
                                &mut self.output,
                                "(_{} ? pace_any_from_rc({}, {}, (void*)_{}) : NULL)",
                                src.0, tag, type_id, src.0
                            )
                            .unwrap();
                        }
                    },
                    _ => {
                        let (tag, type_id) = Self::any_tag_and_id(src_ty);
                        write!(
                            &mut self.output,
                            "pace_any_from_rc({}, {}, (void*)_{})",
                            tag, type_id, src.0
                        )
                        .unwrap();
                    }
                }
            }
            Rvalue::AnyIs(src, target_ty) => {
                let inner_ty = match target_ty {
                    Ty::Optional(inner) => inner.as_ref(),
                    other => other,
                };
                if *inner_ty == Ty::Any {
                    write!(&mut self.output, "(_{} != NULL)", src.0).unwrap();
                } else {
                    let (tag, type_id) = Self::any_tag_and_id(inner_ty);
                    write!(
                        &mut self.output,
                        "pace_any_is(_{}, {}, {}, pace_class_is_subclass)",
                        src.0, tag, type_id
                    )
                    .unwrap();
                }
            }
            Rvalue::AnyAsOpt(src, target_ty) => {
                let inner_ty = match target_ty {
                    Ty::Optional(inner) => inner.as_ref(),
                    other => other,
                };
                match inner_ty {
                    Ty::Int => write!(&mut self.output, "pace_any_as_opt_int(_{})", src.0).unwrap(),
                    Ty::Float => write!(&mut self.output, "pace_any_as_opt_float(_{})", src.0).unwrap(),
                    Ty::Bool => write!(&mut self.output, "pace_any_as_opt_bool(_{})", src.0).unwrap(),
                    Ty::Any => write!(&mut self.output, "(struct PaceAny*)pace_retain_ptr((void*)_{})", src.0).unwrap(),
                    _ => {
                        let (tag, type_id) = Self::any_tag_and_id(inner_ty);
                        let opt_c_ty = self.emit_c_type(&Ty::Optional(Box::new(inner_ty.clone())));
                        write!(
                            &mut self.output,
                            "({})pace_any_as_rc(_{}, {}, {}, pace_class_is_subclass)",
                            opt_c_ty, src.0, tag, type_id
                        )
                        .unwrap();
                    }
                }
            }
            Rvalue::UnboxAny(src, target_ty) => {
                match target_ty {
                    Ty::Int => write!(&mut self.output, "pace_any_unbox_int(_{})", src.0).unwrap(),
                    Ty::Float => write!(&mut self.output, "pace_any_unbox_float(_{})", src.0).unwrap(),
                    Ty::Bool => write!(&mut self.output, "pace_any_unbox_bool(_{})", src.0).unwrap(),
                    Ty::Struct(id) => {
                        write!(
                            &mut self.output,
                            "*(struct pace_{}*)pace_any_unbox_boxed_ptr(_{}, PACE_ANY_STRUCT, {})",
                            id.0, src.0, id.0
                        )
                        .unwrap();
                    }
                    Ty::Enum(id) => {
                        write!(
                            &mut self.output,
                            "*(struct pace_{}*)pace_any_unbox_boxed_ptr(_{}, PACE_ANY_ENUM, {})",
                            id.0, src.0, id.0
                        )
                        .unwrap();
                    }
                    Ty::Optional(inner) => {
                        match inner.as_ref() {
                            Ty::Int => write!(&mut self.output, "pace_any_as_opt_int(_{})", src.0).unwrap(),
                            Ty::Float => write!(&mut self.output, "pace_any_as_opt_float(_{})", src.0).unwrap(),
                            Ty::Bool => write!(&mut self.output, "pace_any_as_opt_bool(_{})", src.0).unwrap(),
                            other => {
                                let (tag, type_id) = Self::any_tag_and_id(other);
                                let opt_c_ty = self.emit_c_type(target_ty);
                                write!(
                                    &mut self.output,
                                    "({})pace_any_as_rc(_{}, {}, {}, pace_class_is_subclass)",
                                    opt_c_ty, src.0, tag, type_id
                                )
                                .unwrap();
                            }
                        }
                    }
                    _ => {
                        let (tag, type_id) = Self::any_tag_and_id(target_ty);
                        let c_ty = self.emit_c_type(target_ty);
                        write!(
                            &mut self.output,
                            "({})pace_any_unbox_rc(_{}, {}, {}, pace_class_is_subclass)",
                            c_ty, src.0, tag, type_id
                        )
                        .unwrap();
                    }
                }
            }
        }
    }

    fn any_tag_and_id(ty: &Ty) -> (&'static str, u32) {
        match ty {
            Ty::Void | Ty::Never => ("PACE_ANY_UNIT", 0),
            Ty::Int => ("PACE_ANY_INT", 0),
            Ty::Float => ("PACE_ANY_FLOAT", 0),
            Ty::Bool => ("PACE_ANY_BOOL", 0),
            Ty::String => ("PACE_ANY_STRING", 0),
            Ty::List(_) => ("PACE_ANY_LIST", Self::any_collection_type_id(ty)),
            Ty::Map(_, _) => ("PACE_ANY_MAP", Self::any_collection_type_id(ty)),
            Ty::Set(_) => ("PACE_ANY_SET", Self::any_collection_type_id(ty)),
            Ty::StringBuilder => ("PACE_ANY_STRING_BUILDER", 0),
            Ty::Closure(_, _) | Ty::Function(_, _) => ("PACE_ANY_CLOSURE", 0),
            Ty::Class(id) => ("PACE_ANY_CLASS", id.0),
            Ty::Struct(id) => ("PACE_ANY_STRUCT", id.0),
            Ty::Enum(id) => ("PACE_ANY_ENUM", id.0),
            Ty::Actor(id) => ("PACE_ANY_ACTOR", id.0),
            Ty::Ptr => ("PACE_ANY_PTR", 0),
            Ty::Any | Ty::Optional(_) | Ty::Future(_) | Ty::Result(_, _) => ("PACE_ANY_UNIT", 0),
        }
    }

    fn any_collection_type_id(ty: &Ty) -> u32 {
        fn mix(h: &mut u32, byte: u8) {
            *h ^= byte as u32;
            *h = h.wrapping_mul(16777619);
        }
        fn mix_u32(h: &mut u32, val: u32) {
            for b in val.to_le_bytes() {
                mix(h, b);
            }
        }
        fn hash_ty(h: &mut u32, t: &Ty) {
            match t {
                Ty::Void => mix(h, 1),
                Ty::Never => mix(h, 2),
                Ty::Int => mix(h, 3),
                Ty::Float => mix(h, 4),
                Ty::Bool => mix(h, 5),
                Ty::String => mix(h, 6),
                Ty::StringBuilder => mix(h, 7),
                Ty::Ptr => mix(h, 8),
                Ty::Any => mix(h, 9),
                Ty::List(inner) => {
                    mix(h, 10);
                    hash_ty(h, inner);
                }
                Ty::Map(k, v) => {
                    mix(h, 11);
                    hash_ty(h, k);
                    hash_ty(h, v);
                }
                Ty::Set(inner) => {
                    mix(h, 12);
                    hash_ty(h, inner);
                }
                Ty::Optional(inner) => {
                    mix(h, 13);
                    hash_ty(h, inner);
                }
                Ty::Result(ok, err) => {
                    mix(h, 14);
                    hash_ty(h, ok);
                    hash_ty(h, err);
                }
                Ty::Future(inner) => {
                    mix(h, 15);
                    hash_ty(h, inner);
                }
                Ty::Class(id) => {
                    mix(h, 16);
                    mix_u32(h, id.0);
                }
                Ty::Struct(id) => {
                    mix(h, 17);
                    mix_u32(h, id.0);
                }
                Ty::Enum(id) => {
                    mix(h, 18);
                    mix_u32(h, id.0);
                }
                Ty::Actor(id) => {
                    mix(h, 19);
                    mix_u32(h, id.0);
                }
                Ty::Function(ps, r) | Ty::Closure(ps, r) => {
                    mix(h, 20);
                    mix_u32(h, ps.len() as u32);
                    for p in ps {
                        hash_ty(h, p);
                    }
                    hash_ty(h, r);
                }
            }
        }
        let mut h = 2166136261u32;
        hash_ty(&mut h, ty);
        if h == 0 { 1 } else { h }
    }
}

pub(super) fn format_c_int_literal(raw: &str) -> String {
    let clean = raw.replace('_', "");
    let (sign, rest) = if let Some(stripped) = clean.strip_prefix('-') {
        ("-", stripped)
    } else {
        ("", clean.as_str())
    };
    if let Some(bin) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        if let Ok(v) = i128::from_str_radix(bin, 2) {
            return format!("{}{}", sign, v);
        }
    } else if let Some(oct) = rest.strip_prefix("0o").or_else(|| rest.strip_prefix("0O"))
        && let Ok(v) = i128::from_str_radix(oct, 8) {
            return format!("{}{}", sign, v);
        }
    clean
}

impl CGenerator {
    pub(super) fn is_fast_primitive_print_ty(ty: &Ty) -> bool {
        if Self::is_primitive_opt(ty).is_some() {
            return true;
        }
        match ty {
            Ty::Int | Ty::Float | Ty::Bool | Ty::String => true,
            Ty::Optional(inner) => matches!(inner.as_ref(), Ty::String),
            _ => false,
        }
    }

    fn emit_unbox_void_ptr_expr(&self, ptr_expr: &str, ty: &Ty) -> String {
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

    pub(super) fn emit_append_value_to_sb(
        &mut self,
        sb: &str,
        expr: &str,
        raw_ty: &Ty,
        depth: usize,
        counter: &mut usize,
    ) {
        if depth >= 4 {
            writeln!(
                &mut self.output,
                "        pace_sb_append_cstr_len({}, \"...\", 3);",
                sb
            )
            .unwrap();
            return;
        }
        let id = *counter;
        *counter += 1;

        if Self::is_primitive_opt(raw_ty).is_some()
            && let Ty::Optional(inner) = raw_ty
        {
            let c_ty = self.emit_c_type(raw_ty);
            let tmp = format!("__fmt_opt_{}", id);
            writeln!(
                &mut self.output,
                "        {{ {} {} = {}; if ({}.has_value) {{",
                c_ty, tmp, expr, tmp
            )
            .unwrap();
            self.emit_append_value_to_sb(sb, &format!("{}.value", tmp), inner, depth, counter);
            writeln!(
                &mut self.output,
                "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                sb
            )
            .unwrap();
            return;
        }

        if let Ty::Optional(inner) = raw_ty {
            if Self::is_boxed_collection_ty(inner) {
                let c_ty = self.emit_c_type(raw_ty);
                let tmp = format!("__fmt_bopt_{}", id);
                writeln!(
                    &mut self.output,
                    "        {{ {} {} = {}; if ({}) {{",
                    c_ty, tmp, expr, tmp
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &format!("(*{})", tmp), inner, depth, counter);
                writeln!(
                    &mut self.output,
                    "        }} else {{ pace_sb_append_cstr_len({}, \"null\", 4); }} }}",
                    sb
                )
                .unwrap();
                return;
            }
            self.emit_append_value_to_sb(sb, expr, inner, depth, counter);
            return;
        }

        match raw_ty {
            Ty::Int => {
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_int({}, {});",
                    sb, expr
                )
                .unwrap();
            }
            Ty::Float => {
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_float({}, {});",
                    sb, expr
                )
                .unwrap();
            }
            Ty::Bool => {
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_bool({}, {});",
                    sb, expr
                )
                .unwrap();
            }
            Ty::Void | Ty::Never => {
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"()\", 2);",
                    sb
                )
                .unwrap();
            }
            Ty::String => {
                let tmp = format!("__fmt_str_{}", id);
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceString* {} = {}; if ({}) pace_sb_append({}, {}); else pace_sb_append_cstr_len({}, \"null\", 4); }}",
                    tmp, expr, tmp, sb, tmp, sb
                )
                .unwrap();
            }
            Ty::StringBuilder => {
                let tmp = format!("__fmt_sb_{}", id);
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceStringBuilder* {} = {}; if ({}) {{ struct PaceString* {}_s = pace_sb_to_string({}); pace_sb_append({}, {}_s); pace_release({}_s); }} else pace_sb_append_cstr_len({}, \"null\", 4); }}",
                    tmp, expr, tmp, tmp, tmp, sb, tmp, tmp, sb
                )
                .unwrap();
            }
            Ty::Any => {
                let tmp = format!("__fmt_any_{}", id);
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceString* {} = pace_any_to_string({}); pace_sb_append({}, {}); pace_release({}); }}",
                    tmp, expr, sb, tmp, tmp
                )
                .unwrap();
            }
            Ty::Ptr | Ty::Function(_, _) => {
                let tmp = format!("__fmt_ptr_{}", id);
                writeln!(
                    &mut self.output,
                    "        {{ char {}[32]; int {}_len = snprintf({}, sizeof({}), \"%p\", (void*)({})); if ({}_len > 0) pace_sb_append_cstr_len({}, {}, (size_t){}_len); }}",
                    tmp, tmp, tmp, tmp, expr, tmp, sb, tmp, tmp
                )
                .unwrap();
            }
            Ty::Closure(_, _) => {
                writeln!(
                    &mut self.output,
                    "        if ({}) pace_sb_append_cstr_len({}, \"<fn>\", 4); else pace_sb_append_cstr_len({}, \"null\", 4);",
                    expr, sb, sb
                )
                .unwrap();
            }
            Ty::List(elem) => {
                let lvar = format!("__fmt_list_{}", id);
                let nvar = format!("__fmt_ln_{}", id);
                let ivar = format!("__fmt_li_{}", id);
                let elem_expr = self.emit_unbox_void_ptr_expr(
                    &format!("pace_list_get({}, {})", lvar, ivar),
                    elem,
                );
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceList* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"[\", 1); int64_t {} = pace_list_len({}); for (int64_t {} = 0; {} < {}; {}++) {{ if ({} > 0) pace_sb_append_cstr_len({}, \", \", 2);",
                    lvar, expr, lvar, sb, sb, nvar, lvar, ivar, ivar, nvar, ivar, ivar, sb
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &elem_expr, elem, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"]\", 1); }} }}",
                    sb
                )
                .unwrap();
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
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceMap* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"{{\", 1); int64_t {} = pace_map_capacity({}); int {} = 1; for (int64_t {} = 0; {} < {}; {}++) {{ if (!pace_map_bucket_occupied({}, {})) continue; if (!{}) pace_sb_append_cstr_len({}, \", \", 2); {} = 0;",
                    mvar, expr, mvar, sb, sb, capvar, mvar, firstvar, ivar, ivar, capvar, ivar, mvar, ivar, firstvar, sb, firstvar
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &k_expr, k_ty, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \": \", 2);",
                    sb
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &v_expr, v_ty, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"}}\", 1); }} }}",
                    sb
                )
                .unwrap();
            }
            Ty::Set(elem) => {
                let svar = format!("__fmt_set_{}", id);
                let lvar = format!("__fmt_sl_{}", id);
                let nvar = format!("__fmt_sn_{}", id);
                let ivar = format!("__fmt_si_{}", id);
                let elem_expr = self.emit_unbox_void_ptr_expr(
                    &format!("pace_list_get({}, {})", lvar, ivar),
                    elem,
                );
                writeln!(
                    &mut self.output,
                    "        {{ struct PaceSet* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ struct PaceList* {} = pace_set_to_list({}); pace_sb_append_cstr_len({}, \"#{{\", 2); int64_t {} = pace_list_len({}); for (int64_t {} = 0; {} < {}; {}++) {{ if ({} > 0) pace_sb_append_cstr_len({}, \", \", 2);",
                    svar, expr, svar, sb, lvar, svar, sb, nvar, lvar, ivar, ivar, nvar, ivar, ivar, sb
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &elem_expr, elem, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        }} pace_sb_append_cstr_len({}, \"}}\", 1); pace_release({}); }} }}",
                    sb, lvar
                )
                .unwrap();
            }
            Ty::Result(ok_ty, err_ty) => {
                let rvar = format!("__fmt_res_{}", id);
                let ok_expr = self.emit_unbox_void_ptr_expr(&format!("{}.value", rvar), ok_ty);
                let err_expr = self.emit_unbox_void_ptr_expr(&format!("{}.error", rvar), err_ty);
                writeln!(
                    &mut self.output,
                    "        {{ PaceResult {} = {}; if ({}.is_ok) {{ pace_sb_append_cstr_len({}, \"Ok(\", 3);",
                    rvar, expr, rvar, sb
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &ok_expr, ok_ty, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \")\", 1); }} else {{ pace_sb_append_cstr_len({}, \"Err(\", 4);",
                    sb, sb
                )
                .unwrap();
                self.emit_append_value_to_sb(sb, &err_expr, err_ty, depth + 1, counter);
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \")\", 1); }} }}",
                    sb
                )
                .unwrap();
            }
            Ty::Struct(sid) => {
                if let Some(fields) = self.struct_defs.get(sid).cloned() {
                    let st_var = format!("__fmt_st_{}", id);
                    writeln!(
                        &mut self.output,
                        "        {{ struct pace_{} {} = {}; pace_sb_append_cstr_len({}, \"{{\", 1);",
                        sid.0, st_var, expr, sb
                    )
                    .unwrap();
                    for (idx, field) in fields.iter().enumerate() {
                        if idx > 0 {
                            writeln!(
                                &mut self.output,
                                "        pace_sb_append_cstr_len({}, \", \", 2);",
                                sb
                            )
                            .unwrap();
                        }
                        let prefix = format!("{}: ", field.name);
                        writeln!(
                            &mut self.output,
                            "        pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            prefix,
                            prefix.len()
                        )
                        .unwrap();
                        let fexpr = format!("{}.{}", st_var, field.name);
                        self.emit_append_value_to_sb(sb, &fexpr, &field.ty, depth + 1, counter);
                    }
                    writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"}}\", 1); }}",
                        sb
                    )
                    .unwrap();
                } else {
                    writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"<struct>\", 8);",
                        sb
                    )
                    .unwrap();
                }
            }
            Ty::Class(cid) => {
                if let Some(fields) = self.class_defs.get(cid).cloned() {
                    let cl_var = format!("__fmt_cl_{}", id);
                    writeln!(
                        &mut self.output,
                        "        {{ struct pace_{}* {} = {}; if (!{}) {{ pace_sb_append_cstr_len({}, \"null\", 4); }} else {{ pace_sb_append_cstr_len({}, \"{{\", 1);",
                        cid.0, cl_var, expr, cl_var, sb, sb
                    )
                    .unwrap();
                    let mut printed = 0usize;
                    for field in &fields {
                        if field.name.starts_with("__") {
                            continue;
                        }
                        if printed > 0 {
                            writeln!(
                                &mut self.output,
                                "        pace_sb_append_cstr_len({}, \", \", 2);",
                                sb
                            )
                            .unwrap();
                        }
                        printed += 1;
                        let prefix = format!("{}: ", field.name);
                        writeln!(
                            &mut self.output,
                            "        pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            prefix,
                            prefix.len()
                        )
                        .unwrap();
                        let fexpr = format!("{}->{}", cl_var, field.name);
                        self.emit_append_value_to_sb(sb, &fexpr, &field.ty, depth + 1, counter);
                    }
                    writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"}}\", 1); }} }}",
                        sb
                    )
                    .unwrap();
                } else {
                    writeln!(
                        &mut self.output,
                        "        if ({}) pace_sb_append_cstr_len({}, \"<class>\", 7); else pace_sb_append_cstr_len({}, \"null\", 4);",
                        expr, sb, sb
                    )
                    .unwrap();
                }
            }
            Ty::Actor(_) => {
                writeln!(
                    &mut self.output,
                    "        if ({}) pace_sb_append_cstr_len({}, \"<actor>\", 7); else pace_sb_append_cstr_len({}, \"null\", 4);",
                    expr, sb, sb
                )
                .unwrap();
            }
            Ty::Enum(eid) => {
                if let Some(variants) = self.enum_defs.get(eid).cloned() {
                    let en_var = format!("__fmt_en_{}", id);
                    writeln!(
                        &mut self.output,
                        "        {{ struct pace_{} {} = {}; switch ({}.tag) {{",
                        eid.0, en_var, expr, en_var
                    )
                    .unwrap();
                    for (tag, (v_name, v_fields)) in variants.iter().enumerate() {
                        writeln!(&mut self.output, "        case {}: {{", tag).unwrap();
                        writeln!(
                            &mut self.output,
                            "            pace_sb_append_cstr_len({}, \"{}\", {});",
                            sb,
                            v_name,
                            v_name.len()
                        )
                        .unwrap();
                        if let Some(fields) = v_fields {
                            writeln!(
                                &mut self.output,
                                "            pace_sb_append_cstr_len({}, \"(\", 1);",
                                sb
                            )
                            .unwrap();
                            for (idx, (fname, fty)) in fields.iter().enumerate() {
                                if idx > 0 {
                                    writeln!(
                                        &mut self.output,
                                        "            pace_sb_append_cstr_len({}, \", \", 2);",
                                        sb
                                    )
                                    .unwrap();
                                }
                                let fexpr = format!("{}.payload.{}.{}", en_var, v_name, fname);
                                self.emit_append_value_to_sb(sb, &fexpr, fty, depth + 1, counter);
                            }
                            writeln!(
                                &mut self.output,
                                "            pace_sb_append_cstr_len({}, \")\", 1);",
                                sb
                            )
                            .unwrap();
                        }
                        writeln!(&mut self.output, "            break; }}").unwrap();
                    }
                    writeln!(
                        &mut self.output,
                        "        default: pace_sb_append_cstr_len({}, \"<enum>\", 6); break; }} }}",
                        sb
                    )
                    .unwrap();
                } else {
                    writeln!(
                        &mut self.output,
                        "        pace_sb_append_cstr_len({}, \"<enum>\", 6);",
                        sb
                    )
                    .unwrap();
                }
            }
            Ty::Future(_) => {
                writeln!(
                    &mut self.output,
                    "        pace_sb_append_cstr_len({}, \"<future>\", 8);",
                    sb
                )
                .unwrap();
            }
            Ty::Optional(_) => unreachable!(),
        }
    }
}
