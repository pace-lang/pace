use pace_ast::BinaryOp;
use pace_mir::{Constant, Rvalue};
use pace_ty::Ty;
use std::fmt::Write;

use super::super::CGenerator;

impl CGenerator {
    pub(super) fn generate_rvalue(&mut self, rvalue: &Rvalue, locals: &[Ty], dest_ty: Option<&Ty>) {
        match rvalue {
            Rvalue::Use(local) => {
                let _ = write!(&mut self.output, "_{}", local.0);
            }
            Rvalue::UnaryOp(op, local) => match op {
                pace_ast::UnaryOp::Neg => {
                    let _ = write!(&mut self.output, "-_{}", local.0);
                }
                pace_ast::UnaryOp::Not => {
                    let _ = write!(&mut self.output, "!_{}", local.0);
                }
            },
            Rvalue::Constant(Constant::Int(val)) => {
                let _ = write!(&mut self.output, "{}", format_c_int_literal(val));
            }
            Rvalue::Constant(Constant::Float(val)) => {
                let _ = write!(&mut self.output, "{}", val.replace('_', ""));
            }
            Rvalue::Constant(Constant::Bool(val)) => {
                let _ = write!(&mut self.output, "{}", if *val { "1" } else { "0" });
            }
            Rvalue::Constant(Constant::String(val)) => {
                let unquoted = val
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(val);
                if let Some(&idx) = self.string_pool.get(unquoted) {
                    let _ = write!(&mut self.output, "(&__pace_str_lit_{}.str)", idx);
                } else {
                    let _ = write!(&mut self.output, "pace_string_new(\"{}\")", unquoted);
                }
            }
            Rvalue::Constant(Constant::Bytes(bytes)) => {
                if bytes.is_empty() {
                    self.output.push_str("pace_bytes_from_raw(NULL, 0)");
                } else {
                    self.output.push_str("pace_bytes_from_raw((const uint8_t[]){");
                    for (i, b) in bytes.iter().enumerate() {
                        if i > 0 {
                            self.output.push(',');
                        }
                        let _ = write!(&mut self.output, "{}", b);
                    }
                    let _ = write!(&mut self.output, "}}, {})", bytes.len());
                }
            }
            Rvalue::BinaryOp(op, lhs, rhs) => {
                if matches!(op, BinaryOp::NullCoalesce) {
                    if Self::is_primitive_opt(&locals[lhs.0 as usize]).is_some() {
                        if Self::is_primitive_opt(&locals[rhs.0 as usize]).is_some() {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? _{} : _{})",
                                lhs.0, lhs.0, rhs.0
                            );
                        } else {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? _{}.value : _{})",
                                lhs.0, lhs.0, rhs.0
                            );
                        }
                    } else if let Some(sid) = Self::is_opt_struct(&locals[lhs.0 as usize])
                        && Self::is_boxed_collection_ty(&locals[rhs.0 as usize])
                    {
                        let _ = sid;
                        let _ = write!(
                            &mut self.output,
                            "(_{}.has_value ? _{}.value : _{})",
                            lhs.0, lhs.0, rhs.0
                        );
                    } else if Self::is_opt_enum(&locals[lhs.0 as usize]).is_some()
                        && Self::is_boxed_collection_ty(&locals[rhs.0 as usize])
                    {
                        let _ = write!(
                            &mut self.output,
                            "(_{}.tag != -1 ? _{} : _{})",
                            lhs.0, lhs.0, rhs.0
                        );
                    } else if Self::is_opt_result(&locals[lhs.0 as usize])
                        && Self::is_boxed_collection_ty(&locals[rhs.0 as usize])
                    {
                        let _ = write!(
                            &mut self.output,
                            "(_{}.is_ok != -1 ? _{} : _{})",
                            lhs.0, lhs.0, rhs.0
                        );
                    } else if matches!(&locals[lhs.0 as usize], Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
                        && Self::is_boxed_collection_ty(&locals[rhs.0 as usize])
                    {
                        let _ = write!(
                            &mut self.output,
                            "(_{} != NULL ? *_{} : _{})",
                            lhs.0, lhs.0, rhs.0
                        );
                    } else {
                        let _ = write!(
                            &mut self.output,
                            "_{} != 0 ? _{} : _{}",
                            lhs.0, lhs.0, rhs.0
                        );
                    }
                } else if matches!(op, BinaryOp::And) {
                    let _ = write!(&mut self.output, "_{} && _{}", lhs.0, rhs.0);
                } else if matches!(op, BinaryOp::Or) {
                    let _ = write!(&mut self.output, "_{} || _{}", lhs.0, rhs.0);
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

                    let lhs_opt_val = Self::is_unboxed_value_opt(&locals[lhs.0 as usize]);
                    let rhs_opt_val = Self::is_unboxed_value_opt(&locals[rhs.0 as usize]);
                    if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && ((lhs_opt_val && rhs_null) || (rhs_opt_val && lhs_null))
                    {
                        let opt_local = if lhs_opt_val { lhs.0 } else { rhs.0 };
                        let opt_ty = if lhs_opt_val {
                            &locals[lhs.0 as usize]
                        } else {
                            &locals[rhs.0 as usize]
                        };
                        let is_eq = matches!(op, BinaryOp::EqEq);
                        let is_none_expr = if Self::is_opt_struct(opt_ty).is_some() {
                            format!("(!_{}.has_value)", opt_local)
                        } else if Self::is_opt_enum(opt_ty).is_some() {
                            format!("(_{}.tag == -1)", opt_local)
                        } else {
                            format!("(_{}.is_ok == -1)", opt_local)
                        };
                        if is_eq {
                            self.output.push_str(&is_none_expr);
                        } else {
                            let _ = write!(&mut self.output, "(!{})", is_none_expr);
                        }
                    } else if is_any_eq {
                        if matches!(op, BinaryOp::NotEq) {
                            let _ =
                                write!(&mut self.output, "!pace_any_eq(_{}, _{})", lhs.0, rhs.0);
                        } else {
                            let _ = write!(&mut self.output, "pace_any_eq(_{}, _{})", lhs.0, rhs.0);
                        }
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq) && (lhs_opt || rhs_opt)
                    {
                        let is_eq = matches!(op, BinaryOp::EqEq);
                        if lhs_opt && rhs_null {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value {} 0)",
                                lhs.0,
                                if is_eq { "==" } else { "!=" }
                            );
                        } else if rhs_opt && lhs_null {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value {} 0)",
                                rhs.0,
                                if is_eq { "==" } else { "!=" }
                            );
                        } else if lhs_opt && rhs_opt {
                            if is_eq {
                                let _ = write!(
                                    &mut self.output,
                                    "(_{}.has_value == _{}.has_value && (!_{}.has_value || _{}.value == _{}.value))",
                                    lhs.0, rhs.0, lhs.0, lhs.0, rhs.0
                                );
                            } else {
                                let _ = write!(
                                    &mut self.output,
                                    "(_{}.has_value != _{}.has_value || (_{}.has_value && _{}.value != _{}.value))",
                                    lhs.0, rhs.0, lhs.0, lhs.0, rhs.0
                                );
                            }
                        } else if lhs_opt {
                            if is_eq {
                                let _ = write!(
                                    &mut self.output,
                                    "(_{}.has_value && _{}.value == _{})",
                                    lhs.0, lhs.0, rhs.0
                                );
                            } else {
                                let _ = write!(
                                    &mut self.output,
                                    "(!_{}.has_value || _{}.value != _{})",
                                    lhs.0, lhs.0, rhs.0
                                );
                            }
                        } else if is_eq {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value && _{} == _{}.value)",
                                rhs.0, lhs.0, rhs.0
                            );
                        } else {
                            let _ = write!(
                                &mut self.output,
                                "(!_{}.has_value || _{} != _{}.value)",
                                rhs.0, lhs.0, rhs.0
                            );
                        }
                    } else if is_string && matches!(op, BinaryOp::EqEq) {
                        let _ = write!(
                            &mut self.output,
                            "pace_string_equals(_{}, _{})",
                            lhs.0, rhs.0
                        );
                    } else if is_string && matches!(op, BinaryOp::NotEq) {
                        let _ = write!(
                            &mut self.output,
                            "!pace_string_equals(_{}, _{})",
                            lhs.0, rhs.0
                        );
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && matches!(&locals[lhs.0 as usize], Ty::Bytes)
                        && matches!(&locals[rhs.0 as usize], Ty::Bytes)
                    {
                        let neg = if matches!(op, BinaryOp::NotEq) {
                            "!"
                        } else {
                            ""
                        };
                        let _ = write!(
                            &mut self.output,
                            "{}pace_bytes_eq(_{}, _{})",
                            neg, lhs.0, rhs.0
                        );
                    } else if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                        && matches!(&locals[lhs.0 as usize], Ty::Struct(_) | Ty::Enum(_))
                    {
                        let neg = if matches!(op, BinaryOp::NotEq) {
                            "!"
                        } else {
                            ""
                        };
                        match &locals[lhs.0 as usize] {
                            Ty::Struct(id) => {
                                let _ = write!(
                                    &mut self.output,
                                    "{}pace_eq_struct_{}(_{}, _{})",
                                    neg, id.0, lhs.0, rhs.0
                                );
                            }
                            Ty::Enum(id) => {
                                let _ = write!(
                                    &mut self.output,
                                    "{}pace_eq_enum_{}(_{}, _{})",
                                    neg, id.0, lhs.0, rhs.0
                                );
                            }
                            other => {
                                let _ = write!(
                                    &mut self.output,
                                    "/* ICE: unexpected value equality type {:?} */ 0",
                                    other
                                );
                            }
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
                            let _ = write!(&mut self.output, "!({})", eq_expr);
                        } else {
                            let _ = write!(&mut self.output, "{}", eq_expr);
                        }
                    } else if is_float && matches!(op, BinaryOp::Mod) {
                        let _ = write!(&mut self.output, "fmod(_{}, _{})", lhs.0, rhs.0);
                    } else if !is_float && matches!(op, BinaryOp::Div) {
                        let _ = write!(&mut self.output, "pace_int_div(_{}, _{})", lhs.0, rhs.0);
                    } else if !is_float && matches!(op, BinaryOp::Mod) {
                        let _ = write!(&mut self.output, "pace_int_mod(_{}, _{})", lhs.0, rhs.0);
                    } else if matches!(op, BinaryOp::Shl) {
                        let _ = write!(
                            &mut self.output,
                            "(long long)((unsigned long long)_{} << (_{} & 63))",
                            lhs.0, rhs.0
                        );
                    } else if matches!(op, BinaryOp::Shr) {
                        let _ = write!(&mut self.output, "(_{} >> (_{} & 63))", lhs.0, rhs.0);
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
                            other => {
                                eprintln!(
                                    "ICE: unexpected binary operator {:?} in primitive emit",
                                    other
                                );
                                "=="
                            }
                        };
                        let _ = write!(&mut self.output, "_{} {} _{}", lhs.0, op_str, rhs.0);
                    }
                }
            }
            Rvalue::OptionalFieldAccess(obj, field) => {
                let obj_ty = &locals[obj.0 as usize];
                if Self::is_opt_struct(obj_ty).is_some() {
                    let access = format!("_{}.value.{}", obj.0, field);
                    if let Some(dty) = dest_ty {
                        if let Some(opt_name) = Self::is_primitive_opt(dty) {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? ({}){{1, {}}} : ({}){{0, 0}})",
                                obj.0, opt_name, access, opt_name
                            );
                            return;
                        }
                        if let Some(sid) = Self::is_opt_struct(dty) {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? (PaceOpt_struct_{}){{1, {}}} : (PaceOpt_struct_{}){{0, {{0}}}})",
                                obj.0, sid.0, access, sid.0
                            );
                            return;
                        }
                        if Self::is_unboxed_value_opt(dty) {
                            let c_dty = self.emit_c_type(dty);
                            let default_val = self.emit_c_default_val(dty);
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? {} : ({}){})",
                                obj.0, access, c_dty, default_val
                            );
                            return;
                        }
                    }
                    let _ = write!(
                        &mut self.output,
                        "(_{}.has_value ? {} : NULL)",
                        obj.0, access
                    );
                    return;
                }
                let access = if matches!(obj_ty, Ty::Class(_) | Ty::Optional(_)) {
                    format!("_{}->{}", obj.0, field)
                } else {
                    format!("_{}.{}", obj.0, field)
                };
                if let Some(dty) = dest_ty {
                    if let Some(opt_name) = Self::is_primitive_opt(dty) {
                        let _ = write!(
                            &mut self.output,
                            "(_{} != NULL ? ({}){{1, {}}} : ({}){{0, 0}})",
                            obj.0, opt_name, access, opt_name
                        );
                        return;
                    }
                    if let Some(sid) = Self::is_opt_struct(dty) {
                        let _ = write!(
                            &mut self.output,
                            "(_{} != NULL ? (PaceOpt_struct_{}){{1, {}}} : (PaceOpt_struct_{}){{0, {{0}}}})",
                            obj.0, sid.0, access, sid.0
                        );
                        return;
                    }
                    if Self::is_unboxed_value_opt(dty) {
                        let c_dty = self.emit_c_type(dty);
                        let default_val = self.emit_c_default_val(dty);
                        let _ = write!(
                            &mut self.output,
                            "(_{} != NULL ? {} : ({}){})",
                            obj.0, access, c_dty, default_val
                        );
                        return;
                    }
                }
                let _ = write!(&mut self.output, "(_{} != NULL ? {} : NULL)", obj.0, access);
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
                    let _ = write!(
                        &mut self.output,
                        "{}_{}->func)(_{}->env",
                        fn_ptr, callee.0, callee.0
                    );
                    if !args.is_empty() {
                        self.output.push_str(", ");
                    }
                } else if let Ty::Function(params, ret) = callee_ty {
                    let mut fn_ptr = format!("(({} (*)(", self.emit_c_type(ret));
                    if params.is_empty() {
                        fn_ptr.push_str("void");
                    } else {
                        fn_ptr.push_str(
                            &params
                                .iter()
                                .map(|p| self.emit_c_type(p))
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                    }
                    fn_ptr.push_str("))");
                    let _ = write!(&mut self.output, "{}_{})(", fn_ptr, callee.0);
                } else {
                    let _ = write!(&mut self.output, "_{}(", callee.0);
                }

                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.output.push_str(", ");
                    }
                    let _ = write!(&mut self.output, "_{}", arg.0);
                }
                self.output.push(')');
            }
            Rvalue::BuiltinCall(name, args) => {
                if matches!(
                    name.as_str(),
                    "pace_map_has_custom"
                        | "pace_map_remove_custom"
                        | "pace_set_add_custom"
                        | "pace_set_has_custom"
                        | "pace_set_remove_custom"
                ) && args.len() == 2
                {
                    let _ = write!(
                        &mut self.output,
                        "{}(_{}, (const void*)&_{})",
                        name, args[0].0, args[1].0
                    );
                    return;
                } else if matches!(
                    name.as_str(),
                    "pace_list_contains_opt_int"
                        | "pace_list_contains_opt_float"
                        | "pace_list_index_of_opt_int"
                        | "pace_list_index_of_opt_float"
                ) && args.len() == 2
                {
                    if Self::is_opt_bool(&locals[args[1].0 as usize]) {
                        let ptr_fn = if name == "pace_list_contains_opt_int" {
                            "pace_list_contains_ptr"
                        } else {
                            "pace_list_index_of_ptr"
                        };
                        let _ = write!(
                            &mut self.output,
                            "{}(_{}, pace_opt_bool_to_ptr(_{}))",
                            ptr_fn, args[0].0, args[1].0
                        );
                    } else {
                        let _ = write!(
                            &mut self.output,
                            "{}(_{}, _{}.has_value, _{}.value)",
                            name, args[0].0, args[1].0, args[1].0
                        );
                    }
                    return;
                } else if name == "pace_await_fiber" {
                    let _ = write!(&mut self.output, "pace_await_fiber((void*)_{})", args[0].0);
                    return;
                } else if name == "pace_weak_downgrade" || name == "pace_weak_upgrade" {
                    if let Some(d_ty) = dest_ty {
                        let c_ty = self.emit_c_type(d_ty);
                        let _ = write!(
                            &mut self.output,
                            "({}){}((void*)_{})",
                            c_ty, name, args[0].0
                        );
                    } else {
                        let _ = write!(&mut self.output, "{}((void*)_{})", name, args[0].0);
                    }
                    return;
                } else if name == "sleep" {
                    let _ = write!(&mut self.output, "pace_sleep(_{})", args[0].0);
                    return;
                } else if name == "pace_list_push" {
                    let val_ty = &locals[args[1].0 as usize];
                    if Self::is_opt_int_or_float(val_ty) {
                        let raw_ptr = Self::emit_opt_raw_val_ptr(args[1], val_ty);
                        let _ = write!(
                            &mut self.output,
                            "pace_list_push_opt(_{}, _{}.has_value, {})",
                            args[0].0, args[1].0, raw_ptr
                        );
                        return;
                    }
                    let val_cast = self.emit_box_for_collection(args[1], val_ty);
                    let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "pace_list_push_take"
                    } else {
                        "pace_list_push"
                    };
                    let _ = write!(
                        &mut self.output,
                        "{}(_{}, {})",
                        fn_name, args[0].0, val_cast
                    );
                    return;
                } else if name == "pace_list_insert" {
                    let val_ty = &locals[args[2].0 as usize];
                    if Self::is_opt_int_or_float(val_ty) {
                        let raw_ptr = Self::emit_opt_raw_val_ptr(args[2], val_ty);
                        let _ = write!(
                            &mut self.output,
                            "pace_list_insert_opt(_{}, _{}, _{}.has_value, {})",
                            args[0].0, args[1].0, args[2].0, raw_ptr
                        );
                        return;
                    }
                    let val_cast = self.emit_box_for_collection(args[2], val_ty);
                    let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "pace_list_insert_take"
                    } else {
                        "pace_list_insert"
                    };
                    let _ = write!(
                        &mut self.output,
                        "{}(_{}, _{}, {})",
                        fn_name, args[0].0, args[1].0, val_cast
                    );
                    return;
                } else if name == "pace_list_pop" {
                    let _ = write!(&mut self.output, "pace_list_pop(_{})", args[0].0);
                    return;
                } else if name == "ok" {
                    if args.is_empty() {
                        self.output.push_str("(PaceResult){1, NULL, NULL}");
                    } else {
                        let boxed = self.emit_box_for_result(args[0], &locals[args[0].0 as usize]);
                        let _ = write!(&mut self.output, "(PaceResult){{1, {}, NULL}}", boxed);
                    }
                    return;
                } else if name == "error" {
                    let boxed = self.emit_box_for_result(args[0], &locals[args[0].0 as usize]);
                    let _ = write!(&mut self.output, "(PaceResult){{0, NULL, {}}}", boxed);
                    return;
                } else if name == "assert" {
                    if args.len() == 1 {
                        let _ = write!(&mut self.output, "pace_assert(_{}, NULL)", args[0].0);
                    } else {
                        let _ = write!(
                            &mut self.output,
                            "pace_assert(_{}, _{})",
                            args[0].0, args[1].0
                        );
                    }
                    return;
                } else if name == "panic" {
                    let _ = write!(&mut self.output, "pace_panic_str(_{})", args[0].0);
                    return;
                }

                if (name == "print" || name == "println")
                    && args.len() == 1
                    && Self::is_primitive_opt(&locals[args[0].0 as usize]).is_some()
                {
                    let suffix = if name == "print" { "_raw" } else { "" };
                    let base_fn = match &locals[args[0].0 as usize] {
                        Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Float) => {
                            "pace_print_float"
                        }
                        Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Bool) => {
                            "pace_print_bool"
                        }
                        _ => "pace_print_int",
                    };
                    let _ = write!(
                        &mut self.output,
                        "if (_{}.has_value) {{ {}{}(_{}.value); }} else {{ pace_print_string{}(NULL); }}",
                        args[0].0, base_fn, suffix, args[0].0, suffix
                    );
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
                            if is_raw {
                                "pace_print_string_raw"
                            } else {
                                "pace_print_string"
                            }
                        } else if matches!(ty, Ty::Float) {
                            if is_raw {
                                "pace_print_float_raw"
                            } else {
                                "pace_print_float"
                            }
                        } else if matches!(ty, Ty::Bool) {
                            if is_raw {
                                "pace_print_bool_raw"
                            } else {
                                "pace_print_bool"
                            }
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
                let _ = write!(&mut self.output, "{}(", c_name);
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        self.output.push_str(", ");
                    }
                    if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                        let _ = write!(&mut self.output, "(void*)_{}", arg.0);
                    } else {
                        let _ = write!(&mut self.output, "_{}", arg.0);
                    }
                }
                self.output.push(')');
            }
            Rvalue::GlobalCall(name, args) => {
                if let Some(ext) = self.extern_fns.get(name).cloned() {
                    let returns_str = ext.return_type == Ty::String;
                    let returns_ptr = matches!(ext.return_type, Ty::Ptr(_));
                    if returns_str {
                        let _ = write!(&mut self.output, "pace_ffi_cstr_to_pace(");
                    } else if returns_ptr {
                        let ret_c = self.emit_c_type(&ext.return_type);
                        let _ = write!(&mut self.output, "({})", ret_c);
                    }
                    let _ = write!(&mut self.output, "{}(", ext.c_name);
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            let _ = write!(&mut self.output, ", ");
                        }
                        if ext.params.get(i) == Some(&Ty::String) {
                            let _ = write!(&mut self.output, "pace_ffi_pace_to_cstr(_{})", arg.0);
                        } else if let Some(p_ty @ (Ty::Closure(_, _) | Ty::Function(_, _))) =
                            ext.params.get(i)
                        {
                            let sig_key = self.emit_ffi_c_type(p_ty);
                            if let Some(fn_name) = self.current_fn_global_reads.get(arg)
                                && let Some(cb_name) = self
                                    .ffi_callback_trampolines
                                    .get(&(fn_name.clone(), sig_key))
                            {
                                let _ = write!(&mut self.output, "{}", cb_name);
                            } else {
                                let _ = write!(&mut self.output, "_{}", arg.0);
                            }
                        } else if ext.params.get(i) == Some(&Ty::Bool) {
                            let _ = write!(&mut self.output, "(bool)(_{} != 0)", arg.0);
                        } else if ext.params.get(i) == Some(&Ty::Int) {
                            let _ = write!(&mut self.output, "(int64_t)_{}", arg.0);
                        } else if self.emit_c_type(&locals[arg.0 as usize]).contains('*') {
                            let _ = write!(&mut self.output, "(void*)_{}", arg.0);
                        } else {
                            let _ = write!(&mut self.output, "_{}", arg.0);
                        }
                    }
                    let _ = write!(&mut self.output, ")");
                    if returns_str {
                        let _ = write!(&mut self.output, ")");
                    }
                } else {
                    let _ = write!(&mut self.output, "{}(", name);
                    for (i, arg) in args.iter().enumerate() {
                        if i > 0 {
                            let _ = write!(&mut self.output, ", ");
                        }
                        if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                            let _ = write!(&mut self.output, "(void*)_{}", arg.0);
                        } else {
                            let _ = write!(&mut self.output, "_{}", arg.0);
                        }
                    }
                    let _ = write!(&mut self.output, ")");
                }
            }
            Rvalue::VirtualCall(idx, obj_local, args) => {
                let _ = write!(
                    &mut self.output,
                    "_{}->vtable->m{}((void*)_{}",
                    obj_local.0, idx, obj_local.0
                );
                for arg in args {
                    if self.emit_c_type(&locals[arg.0 as usize]).contains("*") {
                        let _ = write!(&mut self.output, ", (void*)_{}", arg.0);
                    } else {
                        let _ = write!(&mut self.output, ", _{}", arg.0);
                    }
                }
                let _ = write!(&mut self.output, ")");
            }
            Rvalue::MakeDynTrait(src, src_ty, trait_id) => {
                let (tag, type_id) = Self::any_tag_and_id(src_ty);
                let data_expr = if Self::is_refcounted_ptr(src_ty) {
                    format!("pace_retain_ptr((void*)_{})", src.0)
                } else {
                    match src_ty {
                        Ty::Struct(sid) => format!("pace_struct_{}_box_alloc(_{})", sid.0, src.0),
                        Ty::Enum(eid) => format!("pace_enum_{}_box_alloc(_{})", eid.0, src.0),
                        Ty::Void | Ty::Never => "NULL".to_string(),
                        _ => {
                            let c_ty = self.emit_c_type(src_ty);
                            format!(
                                "memcpy(pace_alloc(sizeof({}), NULL), &_{}, sizeof({}))",
                                c_ty, src.0, c_ty
                            )
                        }
                    }
                };
                let _ = write!(
                    &mut self.output,
                    "pace_make_dyn_trait({}, &pace_dyn_vtable_{}_{}_{})",
                    data_expr, tag, type_id, trait_id.0
                );
            }
            Rvalue::DynCall(trait_id, idx, obj_local, args) => {
                let _ = write!(
                    &mut self.output,
                    "((struct pace_dyn_{}*)_{})->vtable->m{}(((struct pace_dyn_{}*)_{})->data",
                    trait_id.0, obj_local.0, idx, trait_id.0, obj_local.0
                );
                for arg in args {
                    let _ = write!(&mut self.output, ", _{}", arg.0);
                }
                let _ = write!(&mut self.output, ")");
            }
            Rvalue::GlobalRead(name) => {
                if let Some(ec) = self.extern_consts.get(name) {
                    if ec.ty == Ty::String {
                        let _ = write!(&mut self.output, "pace_ffi_cstr_to_pace({})", ec.c_name);
                    } else {
                        let _ = write!(&mut self.output, "{}", ec.c_name);
                    }
                } else {
                    let _ = write!(&mut self.output, "{}", name);
                }
            }
            Rvalue::FieldAccess(obj, field) => {
                let is_ptr = matches!(
                    locals[obj.0 as usize],
                    Ty::Class(_) | Ty::Actor(_) | Ty::Optional(_)
                );
                if is_ptr {
                    let _ = write!(&mut self.output, "_{}->{}", obj.0, field);
                } else {
                    let _ = write!(&mut self.output, "_{}.{}", obj.0, field);
                }
            }
            Rvalue::Instantiate(ty, fields) => match ty {
                Ty::Struct(id) => {
                    let _ = write!(&mut self.output, "(struct pace_{}){{ ", id.0);
                    if fields.is_empty() {
                        self.output.push('0');
                    } else {
                        for (i, arg) in fields.iter().enumerate() {
                            if i > 0 {
                                self.output.push_str(", ");
                            }
                            let _ = write!(&mut self.output, "_{}", arg.0);
                        }
                    }
                    self.output.push_str(" }");
                }
                Ty::Class(id) | Ty::Actor(id) => {
                    let is_actor = matches!(ty, Ty::Actor(_));
                    let has_vtable = self.vtable_classes.contains(id);
                    let _ = write!(
                        &mut self.output,
                        "memcpy(pace_alloc(sizeof(struct pace_{}), pace_{}_deinit), &(struct pace_{}){{ ",
                        id.0, id.0, id.0
                    );
                    let mut need_comma = false;
                    if has_vtable {
                        let _ = write!(&mut self.output, "&pace_{}_vtable_inst", id.0);
                        need_comma = true;
                    }
                    if is_actor {
                        if need_comma {
                            self.output.push_str(", ");
                        }
                        self.output
                            .push_str("PTHREAD_MUTEX_INITIALIZER, NULL, NULL, 0");
                        need_comma = true;
                    }
                    if !fields.is_empty() {
                        for arg in fields {
                            if need_comma {
                                self.output.push_str(", ");
                            }
                            let _ = write!(&mut self.output, "_{}", arg.0);
                            need_comma = true;
                        }
                    } else if !need_comma {
                        self.output.push('0');
                    }
                    let _ = write!(&mut self.output, " }}, sizeof(struct pace_{}))", id.0);
                }
                _ => {
                    eprintln!("ICE: Instantiating non-struct/class");
                }
            },
            Rvalue::StackInstantiate(ty, fields) => {
                if let Ty::Class(id) = ty {
                    let has_vtable = self.vtable_classes.contains(id);
                    let _ = write!(&mut self.output, "&(struct pace_{}){{ ", id.0);
                    let mut need_comma = false;
                    if has_vtable {
                        let _ = write!(&mut self.output, "&pace_{}_vtable_inst", id.0);
                        need_comma = true;
                    }
                    for arg in fields {
                        if need_comma {
                            self.output.push_str(", ");
                        }
                        let _ = write!(&mut self.output, "_{}", arg.0);
                        need_comma = true;
                    }
                    if !need_comma {
                        self.output.push('0');
                    }
                    self.output.push_str(" }");
                } else {
                    self.output.push_str("NULL");
                }
            }
            Rvalue::EnumTag(local) => {
                let _ = write!(&mut self.output, "_{}.tag", local.0);
            }
            Rvalue::EnumFieldAccess(obj, variant_name, field_name) => {
                let _ = write!(
                    &mut self.output,
                    "_{}.payload.{}.{}",
                    obj.0, variant_name, field_name
                );
            }
            Rvalue::InstantiateEnum(id, variant_name, fields) => {
                let mut tag = 0;
                let Some(variants) = self.enum_defs.get(id) else {
                    eprintln!("ICE: missing enum definition for id {}", id.0);
                    let _ = write!(&mut self.output, "/* ICE: missing enum {} */ 0", id.0);
                    return;
                };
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
                    let _ = write!(
                        &mut self.output,
                        "(struct pace_{}){{ .tag = {}, .payload = {{ .{} = {{ ",
                        id.0, tag, variant_name
                    );
                    if fields.is_empty() {
                        self.output.push('0');
                    } else {
                        for (i, arg) in fields.iter().enumerate() {
                            if i > 0 {
                                self.output.push_str(", ");
                            }
                            let _ = write!(&mut self.output, "_{}", arg.0);
                        }
                    }
                    self.output.push_str(" } } }");
                } else {
                    let _ = write!(
                        &mut self.output,
                        "(struct pace_{}){{ .tag = {} }}",
                        id.0, tag
                    );
                }
            }
            Rvalue::MakeClosure(func_name, captured_locals) => {
                let env_struct_name = format!("__Env_{}", func_name);
                self.output.push_str("(PaceClosure*)memcpy(pace_alloc(sizeof(PaceClosure), pace_closure_deinit), &(PaceClosure){");
                if captured_locals.is_empty() {
                    let _ = write!(
                        &mut self.output,
                        " .func = (void*){}, .env = NULL }}, sizeof(PaceClosure))",
                        func_name
                    );
                } else {
                    let env_dtor = if self.closure_env_deinits.contains(func_name) {
                        format!("__Env_{}_deinit", func_name)
                    } else {
                        "NULL".to_string()
                    };
                    let _ = write!(
                        &mut self.output,
                        " .func = (void*){}, .env = memcpy(pace_alloc(sizeof(struct {}), {}), &(struct {}){{ ",
                        func_name, env_struct_name, env_dtor, env_struct_name
                    );
                    for (i, arg) in captured_locals.iter().enumerate() {
                        if i > 0 {
                            self.output.push_str(", ");
                        }
                        let _ = write!(&mut self.output, "_{}", arg.0);
                    }
                    let _ = write!(
                        &mut self.output,
                        " }}, sizeof(struct {})) }}, sizeof(PaceClosure))",
                        env_struct_name
                    );
                }
            }
            Rvalue::StackMakeClosure(func_name, captured_locals) => {
                let env_struct_name = format!("__Env_{}", func_name);
                if captured_locals.is_empty() {
                    let _ = write!(
                        &mut self.output,
                        "&(PaceClosure){{ .func = (void*){}, .env = NULL }}",
                        func_name
                    );
                } else {
                    let _ = write!(
                        &mut self.output,
                        "&(PaceClosure){{ .func = (void*){}, .env = &(struct {}){{ ",
                        func_name, env_struct_name
                    );
                    for (i, arg) in captured_locals.iter().enumerate() {
                        if i > 0 {
                            self.output.push_str(", ");
                        }
                        let _ = write!(&mut self.output, "_{}", arg.0);
                    }
                    self.output.push_str(" } }");
                }
            }
            Rvalue::SizeOf(ty) => {
                if *ty == Ty::Void {
                    self.output.push_str("(int64_t)0");
                } else {
                    let c_ty = self.emit_ffi_c_type(ty);
                    let _ = write!(&mut self.output, "(int64_t)sizeof({})", c_ty);
                }
            }
            Rvalue::AlignOf(ty) => {
                if *ty == Ty::Void {
                    self.output.push_str("(int64_t)1");
                } else {
                    let c_ty = self.emit_ffi_c_type(ty);
                    let _ = write!(&mut self.output, "(int64_t)_Alignof({})", c_ty);
                }
            }
            Rvalue::ListNew(elem_ty, cap_local) => {
                let is_ref = matches!(
                    elem_ty,
                    Ty::Class(_)
                        | Ty::Actor(_)
                        | Ty::Future(_)
                        | Ty::String
                        | Ty::List(_)
                        | Ty::Map(_, _)
                        | Ty::Set(_)
                        | Ty::StringBuilder
                        | Ty::Bytes
                        | Ty::Any
                        | Ty::Closure(_, _)
                ) || Self::is_freshly_boxed_in_collection(elem_ty)
                    || matches!(elem_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref {
                    "(void (*)(void*))pace_release"
                } else {
                    "NULL"
                };
                let _ = write!(
                    &mut self.output,
                    "pace_list_new(_{}, {})",
                    cap_local.0, dtor
                );
            }
            Rvalue::ListGet(list_local, idx_local) => {
                let _ = write!(
                    &mut self.output,
                    "pace_list_get(_{}, _{})",
                    list_local.0, idx_local.0
                );
            }
            Rvalue::ArrayNew(elem_ty, arr_len, elems) => {
                let arr_name = Self::array_c_struct_name(elem_ty, *arr_len);
                let _ = write!(&mut self.output, "(struct {}){{ {{", arr_name);
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        let _ = write!(&mut self.output, ", ");
                    }
                    let _ = write!(&mut self.output, "_{}", e.0);
                }
                let _ = write!(&mut self.output, "}} }}");
            }
            Rvalue::ArrayGet(arr_local, idx_local, arr_len) => {
                let _ = write!(
                    &mut self.output,
                    "_{}.data[(size_t)((_{} < 0 || _{} >= {}) ? (pace_panic(\"Array index out of bounds\"), 0) : _{})]",
                    arr_local.0, idx_local.0, idx_local.0, arr_len, idx_local.0
                );
            }
            Rvalue::ArraySet(arr_local, idx_local, val_local, arr_len) => {
                let _ = write!(
                    &mut self.output,
                    "((void)(_{}.data[(size_t)((_{} < 0 || _{} >= {}) ? (pace_panic(\"Array index out of bounds\"), 0) : _{})] = _{}))",
                    arr_local.0, idx_local.0, idx_local.0, arr_len, idx_local.0, val_local.0
                );
            }
            Rvalue::ListSet(list_local, idx_local, val_local) => {
                let val_ty = &locals[val_local.0 as usize];
                if Self::is_opt_int_or_float(val_ty) {
                    let raw_ptr = Self::emit_opt_raw_val_ptr(*val_local, val_ty);
                    let _ = write!(
                        &mut self.output,
                        "pace_list_set_opt(_{}, _{}, _{}.has_value, {})",
                        list_local.0, idx_local.0, val_local.0, raw_ptr
                    );
                } else {
                    let val_cast = self.emit_box_for_collection(*val_local, val_ty);
                    let fn_name = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "pace_list_set_take"
                    } else {
                        "pace_list_set"
                    };
                    let _ = write!(
                        &mut self.output,
                        "{}(_{}, _{}, {})",
                        fn_name, list_local.0, idx_local.0, val_cast
                    );
                }
            }
            Rvalue::MapNew(k_ty, v_ty) => {
                let key_kind = match k_ty {
                    Ty::String => "1",
                    Ty::Float => "2",
                    _ => "0",
                };
                let is_ref = matches!(
                    v_ty,
                    Ty::Class(_)
                        | Ty::Actor(_)
                        | Ty::Future(_)
                        | Ty::String
                        | Ty::List(_)
                        | Ty::Map(_, _)
                        | Ty::Set(_)
                        | Ty::StringBuilder
                        | Ty::Bytes
                        | Ty::Any
                        | Ty::Closure(_, _)
                ) || Self::is_freshly_boxed_in_collection(v_ty)
                    || matches!(v_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref {
                    "(void (*)(void*))pace_release"
                } else {
                    "NULL"
                };
                if let Ty::Struct(sid) = k_ty {
                    let _ = write!(
                        &mut self.output,
                        "pace_map_new_custom(0, &pace_key_ops_{}, {})",
                        sid.0, dtor
                    );
                } else {
                    let _ = write!(&mut self.output, "pace_map_new(0, {}, {})", key_kind, dtor);
                }
            }
            Rvalue::MapNewWithCap(k_ty, v_ty, cap_local) => {
                let key_kind = match k_ty {
                    Ty::String => "1",
                    Ty::Float => "2",
                    _ => "0",
                };
                let is_ref = matches!(
                    v_ty,
                    Ty::Class(_)
                        | Ty::Actor(_)
                        | Ty::Future(_)
                        | Ty::String
                        | Ty::List(_)
                        | Ty::Map(_, _)
                        | Ty::Set(_)
                        | Ty::StringBuilder
                        | Ty::Bytes
                        | Ty::Any
                        | Ty::Closure(_, _)
                ) || Self::is_freshly_boxed_in_collection(v_ty)
                    || matches!(v_ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner));
                let dtor = if is_ref {
                    "(void (*)(void*))pace_release"
                } else {
                    "NULL"
                };
                if let Ty::Struct(sid) = k_ty {
                    let _ = write!(
                        &mut self.output,
                        "pace_map_new_custom(_{}, &pace_key_ops_{}, {})",
                        cap_local.0, sid.0, dtor
                    );
                } else {
                    let _ = write!(
                        &mut self.output,
                        "pace_map_new(_{}, {}, {})",
                        cap_local.0, key_kind, dtor
                    );
                }
            }
            Rvalue::SetNew(elem_ty) => {
                if let Ty::Struct(sid) = elem_ty {
                    let _ = write!(
                        &mut self.output,
                        "pace_set_new_custom(0, &pace_key_ops_{})",
                        sid.0
                    );
                } else {
                    let key_kind = match elem_ty {
                        Ty::String => "1",
                        Ty::Float => "2",
                        _ => "0",
                    };
                    let _ = write!(&mut self.output, "pace_set_new(0, {})", key_kind);
                }
            }
            Rvalue::MapGet(map_local, key_local) => {
                if matches!(&locals[key_local.0 as usize], Ty::Struct(_)) {
                    let _ = write!(
                        &mut self.output,
                        "pace_map_get_custom(_{}, (const void*)&_{}, NULL)",
                        map_local.0, key_local.0
                    );
                } else {
                    let key_suffix = match &locals[key_local.0 as usize] {
                        Ty::String => "str",
                        Ty::Float => "float",
                        _ => "int",
                    };
                    let _ = write!(
                        &mut self.output,
                        "pace_map_get_{}(_{}, _{}, NULL)",
                        key_suffix, map_local.0, key_local.0
                    );
                }
            }
            Rvalue::MapSet(map_local, key_local, val_local) => {
                let key_ty = &locals[key_local.0 as usize];
                let val_ty = &locals[val_local.0 as usize];
                let is_custom = matches!(key_ty, Ty::Struct(_));
                let key_suffix = match key_ty {
                    Ty::String => "str",
                    Ty::Float => "float",
                    Ty::Struct(_) => "custom",
                    _ => "int",
                };
                let key_arg = if is_custom {
                    format!("(const void*)&_{}", key_local.0)
                } else {
                    format!("_{}", key_local.0)
                };
                if Self::is_opt_int_or_float(val_ty) {
                    let raw_ptr = Self::emit_opt_raw_val_ptr(*val_local, val_ty);
                    let _ = write!(
                        &mut self.output,
                        "pace_map_set_{}_opt(_{}, {}, _{}.has_value, {})",
                        key_suffix, map_local.0, key_arg, val_local.0, raw_ptr
                    );
                } else {
                    let val_cast = self.emit_box_for_collection(*val_local, val_ty);
                    let take_suffix = if Self::is_freshly_boxed_in_collection(val_ty) {
                        "_take"
                    } else {
                        ""
                    };
                    let _ = write!(
                        &mut self.output,
                        "pace_map_set_{}{}(_{}, {}, {})",
                        key_suffix, take_suffix, map_local.0, key_arg, val_cast
                    );
                }
            }
            Rvalue::ResultIsOk(res) => {
                let _ = write!(&mut self.output, "(_{}.is_ok == 1)", res.0);
            }
            Rvalue::ResultOk(res) => {
                let _ = write!(&mut self.output, "_{}.value", res.0);
            }
            Rvalue::ResultErr(res) => {
                let _ = write!(&mut self.output, "_{}.error", res.0);
            }
            Rvalue::ResultPropagateErr(res) => {
                let err_is_arc = matches!(
                    &locals[res.0 as usize],
                    Ty::Result(_, err_ty) if Self::is_result_payload_arc_ptr(err_ty)
                );
                if err_is_arc {
                    let _ = write!(
                        &mut self.output,
                        "(PaceResult){{0, NULL, pace_retain_ptr(_{}.error)}}",
                        res.0
                    );
                } else {
                    let _ = write!(
                        &mut self.output,
                        "(PaceResult){{0, NULL, _{}.error}}",
                        res.0
                    );
                }
            }
            Rvalue::OptionIsSome(opt) => {
                let opt_ty = &locals[opt.0 as usize];
                if Self::is_primitive_opt(opt_ty).is_some() || Self::is_opt_struct(opt_ty).is_some()
                {
                    let _ = write!(&mut self.output, "_{}.has_value", opt.0);
                } else if Self::is_opt_enum(opt_ty).is_some() {
                    let _ = write!(&mut self.output, "(_{}.tag != -1)", opt.0);
                } else if Self::is_opt_result(opt_ty) {
                    let _ = write!(&mut self.output, "(_{}.is_ok != -1)", opt.0);
                } else {
                    let _ = write!(&mut self.output, "(_{} != NULL)", opt.0);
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
                let _ = write!(
                    &mut self.output,
                    "memcpy(pace_alloc(sizeof({}), {}), &_{}, sizeof({}))",
                    c_ty, dtor, src.0, c_ty
                );
            }
            Rvalue::StackBoxNew(src) => {
                let src_ty = &locals[src.0 as usize];
                let c_ty = self.emit_c_type(src_ty);
                let _ = write!(&mut self.output, "&({}){{ _{} }}", c_ty, src.0);
            }
            Rvalue::BoxGet(cell, ty) => {
                let c_ty = self.emit_c_type(ty);
                let _ = write!(&mut self.output, "*({}*)_{}", c_ty, cell.0);
            }
            Rvalue::PtrAlloc(elem_ty, count) => {
                let elem_c = if *elem_ty == Ty::Void {
                    "uint8_t".to_string()
                } else {
                    self.emit_c_type(elem_ty)
                };
                let ptr_c = if *elem_ty == Ty::Void {
                    "void*".to_string()
                } else {
                    format!("{}*", elem_c)
                };
                let _ = write!(
                    &mut self.output,
                    "({})pace_raw_malloc((size_t)(_{} > 0 ? _{} : 1), sizeof({}))",
                    ptr_c, count.0, count.0, elem_c
                );
            }
            Rvalue::PtrRead(ptr, elem_ty) => {
                let c_ty = self.emit_c_type(elem_ty);
                let _ = write!(&mut self.output, "*({}*)_{}", c_ty, ptr.0);
            }
            Rvalue::PtrWrite(ptr, val, elem_ty) => {
                let c_ty = self.emit_c_type(elem_ty);
                let _ = write!(&mut self.output, "*({}*)_{} = _{}", c_ty, ptr.0, val.0);
            }
            Rvalue::PtrOffset(ptr, idx, elem_ty) => {
                let c_ty = self.emit_c_type(elem_ty);
                let _ = write!(&mut self.output, "(({}*)_{} + _{})", c_ty, ptr.0, idx.0);
            }
            Rvalue::PtrCast(ptr, target_ty) => {
                let c_ty = self.emit_c_type(target_ty);
                let _ = write!(&mut self.output, "({})((void*)_{})", c_ty, ptr.0);
            }
            Rvalue::PtrFree(ptr) => {
                let _ = write!(&mut self.output, "pace_raw_free((void*)_{})", ptr.0);
            }
            Rvalue::AddrOf(local) => {
                let _ = write!(&mut self.output, "&_{}", local.0);
            }
            Rvalue::BoxAny(src) => {
                let src_ty = &locals[src.0 as usize];
                match src_ty {
                    Ty::Void | Ty::Never => {
                        let _ = write!(&mut self.output, "pace_any_from_unit()");
                    }
                    t if t.is_int() => {
                        let _ =
                            write!(&mut self.output, "pace_any_from_int((long long)_{})", src.0);
                    }
                    Ty::Float | Ty::Float32 => {
                        let _ = write!(&mut self.output, "pace_any_from_float((double)_{})", src.0);
                    }
                    Ty::Bool => {
                        let _ = write!(&mut self.output, "pace_any_from_bool(_{})", src.0);
                    }
                    Ty::Struct(id) => {
                        let _ = write!(
                            &mut self.output,
                            "pace_any_from_boxed(PACE_ANY_STRUCT, {}, pace_struct_{}_box_alloc(_{}))",
                            id.0, id.0, src.0
                        );
                    }
                    Ty::Enum(id) => {
                        let _ = write!(
                            &mut self.output,
                            "pace_any_from_boxed(PACE_ANY_ENUM, {}, pace_enum_{}_box_alloc(_{}))",
                            id.0, id.0, src.0
                        );
                    }
                    Ty::Optional(inner) => match inner.as_ref() {
                        Ty::Void | Ty::Any => {
                            let _ = write!(&mut self.output, "((struct PaceAny*)NULL)");
                        }
                        Ty::Int => {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_int(_{}.value) : NULL)",
                                src.0, src.0
                            );
                        }
                        Ty::Float => {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_float(_{}.value) : NULL)",
                                src.0, src.0
                            );
                        }
                        Ty::Bool => {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_bool(_{}.value) : NULL)",
                                src.0, src.0
                            );
                        }
                        Ty::Struct(id) => {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.has_value ? pace_any_from_boxed(PACE_ANY_STRUCT, {}, pace_struct_{}_box_alloc(_{}.value)) : NULL)",
                                src.0, id.0, id.0, src.0
                            );
                        }
                        Ty::Enum(id) => {
                            let _ = write!(
                                &mut self.output,
                                "(_{}.tag != -1 ? pace_any_from_boxed(PACE_ANY_ENUM, {}, pace_enum_{}_box_alloc(_{})) : NULL)",
                                src.0, id.0, id.0, src.0
                            );
                        }
                        other => {
                            let (tag, type_id) = Self::any_tag_and_id(other);
                            let _ = write!(
                                &mut self.output,
                                "(_{} ? pace_any_from_rc({}, {}, (void*)_{}) : NULL)",
                                src.0, tag, type_id, src.0
                            );
                        }
                    },
                    _ => {
                        let (tag, type_id) = Self::any_tag_and_id(src_ty);
                        let _ = write!(
                            &mut self.output,
                            "pace_any_from_rc({}, {}, (void*)_{})",
                            tag, type_id, src.0
                        );
                    }
                }
            }
            Rvalue::AnyIs(src, target_ty) => {
                let inner_ty = match target_ty {
                    Ty::Optional(inner) => inner.as_ref(),
                    other => other,
                };
                if *inner_ty == Ty::Any {
                    let _ = write!(&mut self.output, "(_{} != NULL)", src.0);
                } else if let Ty::DynTrait(trait_id) = inner_ty {
                    let _ = write!(
                        &mut self.output,
                        "(_{} != NULL && pace_trait_vtable_lookup(_{}->tag, _{}->type_id, {}) != NULL)",
                        src.0, src.0, src.0, trait_id.0
                    );
                } else {
                    let (tag, type_id) = Self::any_tag_and_id(inner_ty);
                    let _ = write!(
                        &mut self.output,
                        "pace_any_is(_{}, {}, {}, pace_class_is_subclass)",
                        src.0, tag, type_id
                    );
                }
            }
            Rvalue::AnyAsOpt(src, target_ty) => {
                let inner_ty = match target_ty {
                    Ty::Optional(inner) => inner.as_ref(),
                    other => other,
                };
                match inner_ty {
                    Ty::Int => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_int(_{})", src.0);
                    }
                    Ty::Float => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_float(_{})", src.0);
                    }
                    Ty::Bool => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_bool(_{})", src.0);
                    }
                    Ty::Any => {
                        let _ = write!(
                            &mut self.output,
                            "(struct PaceAny*)pace_retain_ptr((void*)_{})",
                            src.0
                        );
                    }
                    Ty::DynTrait(trait_id) => {
                        let _ = write!(
                            &mut self.output,
                            "(struct pace_dyn_{}*)pace_any_to_dyn(_{}, {})",
                            trait_id.0, src.0, trait_id.0
                        );
                    }
                    Ty::Struct(id) => {
                        let unbox = if self.ty_has_rc_ownership(inner_ty) {
                            format!("pace_struct_{}_unbox_retain(__ap)", id.0)
                        } else {
                            format!("*(struct pace_{}*)__ap", id.0)
                        };
                        let _ = write!(
                            &mut self.output,
                            "({{ void* __ap = pace_any_as_rc(_{}, PACE_ANY_STRUCT, {}, pace_class_is_subclass); PaceOpt_struct_{} __ar = __ap ? (PaceOpt_struct_{}){{1, {}}} : (PaceOpt_struct_{}){{0, {{0}}}}; if (__ap) pace_release(__ap); __ar; }})",
                            src.0, id.0, id.0, id.0, unbox, id.0
                        );
                    }
                    Ty::Enum(id) => {
                        let unbox = if self.ty_has_rc_ownership(inner_ty) {
                            format!("pace_enum_{}_unbox_retain(__ap)", id.0)
                        } else {
                            format!("*(struct pace_{}*)__ap", id.0)
                        };
                        let _ = write!(
                            &mut self.output,
                            "({{ void* __ap = pace_any_as_rc(_{}, PACE_ANY_ENUM, {}, pace_class_is_subclass); struct pace_{} __ar = __ap ? {} : (struct pace_{}){{-1}}; if (__ap) pace_release(__ap); __ar; }})",
                            src.0, id.0, id.0, unbox, id.0
                        );
                    }
                    _ => {
                        let (tag, type_id) = Self::any_tag_and_id(inner_ty);
                        let opt_c_ty = self.emit_c_type(&Ty::Optional(Box::new(inner_ty.clone())));
                        let _ = write!(
                            &mut self.output,
                            "({})pace_any_as_rc(_{}, {}, {}, pace_class_is_subclass)",
                            opt_c_ty, src.0, tag, type_id
                        );
                    }
                }
            }
            Rvalue::UnboxAny(src, target_ty) => match target_ty {
                Ty::Int => {
                    let _ = write!(&mut self.output, "pace_any_unbox_int(_{})", src.0);
                }
                Ty::Float => {
                    let _ = write!(&mut self.output, "pace_any_unbox_float(_{})", src.0);
                }
                Ty::Bool => {
                    let _ = write!(&mut self.output, "pace_any_unbox_bool(_{})", src.0);
                }
                Ty::Struct(id) => {
                    if self.ty_has_rc_ownership(target_ty) {
                        let _ = write!(
                            &mut self.output,
                            "pace_struct_{}_unbox_retain(pace_any_unbox_boxed_ptr(_{}, PACE_ANY_STRUCT, {}))",
                            id.0, src.0, id.0
                        );
                    } else {
                        let _ = write!(
                            &mut self.output,
                            "*(struct pace_{}*)pace_any_unbox_boxed_ptr(_{}, PACE_ANY_STRUCT, {})",
                            id.0, src.0, id.0
                        );
                    }
                }
                Ty::Enum(id) => {
                    if self.ty_has_rc_ownership(target_ty) {
                        let _ = write!(
                            &mut self.output,
                            "pace_enum_{}_unbox_retain(pace_any_unbox_boxed_ptr(_{}, PACE_ANY_ENUM, {}))",
                            id.0, src.0, id.0
                        );
                    } else {
                        let _ = write!(
                            &mut self.output,
                            "*(struct pace_{}*)pace_any_unbox_boxed_ptr(_{}, PACE_ANY_ENUM, {})",
                            id.0, src.0, id.0
                        );
                    }
                }
                Ty::Optional(inner) => match inner.as_ref() {
                    Ty::Int => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_int(_{})", src.0);
                    }
                    Ty::Float => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_float(_{})", src.0);
                    }
                    Ty::Bool => {
                        let _ = write!(&mut self.output, "pace_any_as_opt_bool(_{})", src.0);
                    }
                    Ty::DynTrait(trait_id) => {
                        let _ = write!(
                            &mut self.output,
                            "(struct pace_dyn_{}*)pace_any_to_dyn(_{}, {})",
                            trait_id.0, src.0, trait_id.0
                        );
                    }
                    other => {
                        let (tag, type_id) = Self::any_tag_and_id(other);
                        let opt_c_ty = self.emit_c_type(target_ty);
                        let _ = write!(
                            &mut self.output,
                            "({})pace_any_as_rc(_{}, {}, {}, pace_class_is_subclass)",
                            opt_c_ty, src.0, tag, type_id
                        );
                    }
                },
                Ty::DynTrait(trait_id) => {
                    let _ = write!(
                        &mut self.output,
                        "(struct pace_dyn_{}*)pace_any_to_dyn(_{}, {})",
                        trait_id.0, src.0, trait_id.0
                    );
                }
                _ => {
                    let (tag, type_id) = Self::any_tag_and_id(target_ty);
                    let c_ty = self.emit_c_type(target_ty);
                    let _ = write!(
                        &mut self.output,
                        "({})pace_any_unbox_rc(_{}, {}, {}, pace_class_is_subclass)",
                        c_ty, src.0, tag, type_id
                    );
                }
            },
        }
    }

    pub(crate) fn any_tag_and_id(ty: &Ty) -> (&'static str, u32) {
        match ty {
            Ty::Void | Ty::Never => ("PACE_ANY_UNIT", 0),
            Ty::Int => ("PACE_ANY_INT", 0),
            Ty::Float => ("PACE_ANY_FLOAT", 0),
            Ty::Bool => ("PACE_ANY_BOOL", 0),
            Ty::String => ("PACE_ANY_STRING", 0),
            Ty::List(_) => ("PACE_ANY_LIST", Self::any_collection_type_id(ty)),
            Ty::Array(_, _) => ("PACE_ANY_STRUCT", Self::any_collection_type_id(ty)),
            Ty::Map(_, _) => ("PACE_ANY_MAP", Self::any_collection_type_id(ty)),
            Ty::Set(_) => ("PACE_ANY_SET", Self::any_collection_type_id(ty)),
            Ty::StringBuilder => ("PACE_ANY_STRING_BUILDER", 0),
            Ty::Bytes => ("PACE_ANY_BYTES", 0),
            Ty::Closure(_, _) | Ty::Function(_, _) => ("PACE_ANY_CLOSURE", 0),
            Ty::Class(id) => ("PACE_ANY_CLASS", id.0),
            Ty::Struct(id) => ("PACE_ANY_STRUCT", id.0),
            Ty::Enum(id) => ("PACE_ANY_ENUM", id.0),
            Ty::Actor(id) => ("PACE_ANY_ACTOR", id.0),
            Ty::DynTrait(id) => ("PACE_ANY_CLASS", id.0),
            Ty::Ptr(_) | Ty::CStr => ("PACE_ANY_PTR", 0),
            Ty::Int8
            | Ty::Int16
            | Ty::Int32
            | Ty::Int64
            | Ty::UInt8
            | Ty::UInt16
            | Ty::UInt32
            | Ty::UInt64 => ("PACE_ANY_INT", 0),
            Ty::Float32 => ("PACE_ANY_FLOAT", 0),
            Ty::Any | Ty::Optional(_) | Ty::Future(_) | Ty::Weak(_) | Ty::Result(_, _) => {
                ("PACE_ANY_UNIT", 0)
            }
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
                Ty::Bytes => mix(h, 16),
                Ty::Ptr(_) => mix(h, 8),
                Ty::CStr => mix(h, 17),
                Ty::UInt8 => mix(h, 18),
                Ty::Int8 => mix(h, 19),
                Ty::Int16 => mix(h, 20),
                Ty::Int32 => mix(h, 21),
                Ty::Int64 => mix(h, 22),
                Ty::UInt16 => mix(h, 23),
                Ty::UInt32 => mix(h, 24),
                Ty::UInt64 => mix(h, 25),
                Ty::Float32 => mix(h, 26),
                Ty::Any => mix(h, 9),
                Ty::List(inner) => {
                    mix(h, 10);
                    hash_ty(h, inner);
                }
                Ty::Array(inner, len) => {
                    mix(h, 27);
                    mix_u32(h, *len as u32);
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
                Ty::Weak(inner) => {
                    mix(h, 25);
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
                Ty::DynTrait(id) => {
                    mix(h, 21);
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
        && let Ok(v) = i128::from_str_radix(oct, 8)
    {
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
