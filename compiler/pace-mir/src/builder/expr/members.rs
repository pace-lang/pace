use crate::mir::*;
use pace_hir::Expr;
use pace_ty::Ty;

use super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    pub(super) fn build_index_on_local(
        &mut self,
        obj_local: Local,
        obj_ty: Ty,
        index: &Expr,
    ) -> Local {
        let idx_local = self.build_expr(index);
        match obj_ty {
            Ty::List(elem_ty) => {
                let temp = self.new_local(*elem_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::ListGet(obj_local, idx_local),
                ));
                self.retain_if_rc(temp);
                temp
            }
            Ty::Array(elem_ty, arr_len) => {
                let temp = self.new_local(*elem_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::ArrayGet(obj_local, idx_local, arr_len),
                ));
                self.retain_if_rc(temp);
                temp
            }
            Ty::Bytes => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_bytes_get".to_string(), vec![obj_local, idx_local]),
                ));
                temp
            }
            Ty::Map(_, val_ty) => {
                let temp = self.new_local(Self::wrap_optional(&val_ty));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::MapGet(obj_local, idx_local),
                ));
                self.retain_if_rc(temp);
                temp
            }
            other => {
                eprintln!("ICE: Indexing non-collection type {:?}", other);
                self.new_local(Ty::Int)
            }
        }
    }

    pub(super) fn build_optional_index(
        &mut self,
        opt_local: Local,
        inner_ty: Ty,
        index: &Expr,
    ) -> Local {
        let elem_ty = match &inner_ty {
            Ty::List(e) => (**e).clone(),
            Ty::Map(_, v) => (**v).clone(),
            Ty::Bytes => Ty::Int,
            _ => Ty::Int,
        };
        let res_ty = Self::wrap_optional(&elem_ty);
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let res = self.new_local(res_ty.clone());
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let val = self.build_index_on_local(unwrapped, inner_ty, index);
        let val_coerced = self.coerce_to_ty(val, &res_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(val_coerced),
        ));
        self.retain_if_rc(res);
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = else_bb;
        let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
        self.push_stmt(Statement::Assign(
            Lvalue::Local(null_local),
            Rvalue::Constant(Constant::Int("0".to_string())),
        ));
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(null_local),
        ));
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    pub(super) fn build_optional_member(
        &mut self,
        opt_local: Local,
        inner_ty: Ty,
        member: &pace_span::Symbol,
    ) -> Local {
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let placeholder_ty = Ty::Optional(Box::new(Ty::Void));
        let res = self.new_local(placeholder_ty);
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let val = self.build_member_on_local(unwrapped, inner_ty, member);
        let val_ty = self.locals[val.0 as usize].clone();
        let res_ty = Self::wrap_optional(&val_ty);
        self.locals[res.0 as usize] = res_ty.clone();
        if Self::is_rc_ty(&res_ty) {
            self.register_scope_managed_local(res);
        }
        let val_coerced = self.coerce_to_ty(val, &res_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(val_coerced),
        ));
        self.retain_if_rc(res);
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = else_bb;
        let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
        self.push_stmt(Statement::Assign(
            Lvalue::Local(null_local),
            Rvalue::Constant(Constant::Int("0".to_string())),
        ));
        self.push_stmt(Statement::Assign(
            Lvalue::Local(res),
            Rvalue::Use(null_local),
        ));
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    pub(super) fn try_build_extension_method_call(
        &mut self,
        obj_local: Local,
        obj_ty: &Ty,
        member: &pace_span::Symbol,
        span: Option<&pace_span::Span>,
        args: &[pace_hir::HirCallArg],
    ) -> Option<Local> {
        let mut ext_mangled = span
            .and_then(|s| self.resolved_member_methods.get(s).cloned())
            .filter(|n| n.contains("___ext_"))?;
        if let Some(Ty::Function(ptys, _)) = self.methods_env.get(&ext_mangled)
            && ptys.first() != Some(obj_ty)
        {
            let suffix = format!("_{}", member);
            if let Some((matched_name, _)) = self.methods_env.iter().find(|(k, v)| {
                k.contains("___ext_")
                    && k.ends_with(&suffix)
                    && matches!(v, Ty::Function(p, _) if p.first() == Some(obj_ty))
            }) {
                ext_mangled = matched_name.clone();
            }
        }
        let Ty::Function(ptys, ret) = self.methods_env.get(&ext_mangled).cloned()? else {
            return None;
        };
        let (param_names, param_defaults) = self.lookup_fn_param_info(&ext_mangled, true);
        let mut all_args = vec![obj_local];
        all_args.extend(self.build_ordered_call_args(
            args,
            param_names.as_deref(),
            param_defaults.as_deref(),
            ptys.get(1..).unwrap_or(&[]),
        ));
        self.coerce_optional_args(&ptys, &mut all_args);
        let temp = self.new_local((*ret).clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::GlobalCall(ext_mangled, all_args),
        ));
        Some(temp)
    }

    pub(super) fn build_optional_method_call(
        &mut self,
        opt_local: Local,
        inner_ty: Ty,
        member: &pace_span::Symbol,
        span: &pace_span::Span,
        args: &[pace_hir::HirCallArg],
    ) -> Local {
        let cond = self.new_local(Ty::Bool);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(cond),
            Rvalue::OptionIsSome(opt_local),
        ));
        let placeholder_ty = Ty::Optional(Box::new(Ty::Void));
        let res = self.new_local(placeholder_ty);
        let then_bb = self.new_block();
        let else_bb = self.new_block();
        let merge_bb = self.new_block();
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
            cond,
            then_block: then_bb,
            else_block: else_bb,
        });

        self.current_block = then_bb;
        let unwrapped = self.new_local(inner_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(unwrapped),
            Rvalue::Use(opt_local),
        ));
        self.retain_if_rc(unwrapped);
        let call_val = self
            .try_build_extension_method_call(unwrapped, &inner_ty, member, Some(span), args)
            .unwrap_or_else(|| {
                self.build_instance_method_on_local(unwrapped, inner_ty, member, args)
            });
        let call_ty = self.locals[call_val.0 as usize].clone();
        if matches!(call_ty, Ty::Void | Ty::Never) {
            self.locals[res.0 as usize] = Ty::Void;
        } else {
            let res_ty = Self::wrap_optional(&call_ty);
            self.locals[res.0 as usize] = res_ty.clone();
            if Self::is_rc_ty(&res_ty) {
                self.register_scope_managed_local(res);
            }
            let coerced = self.coerce_to_ty(call_val, &res_ty);
            self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(coerced)));
            self.retain_if_rc(res);
        }
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = else_bb;
        if !matches!(self.locals[res.0 as usize], Ty::Void) {
            let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(null_local),
                Rvalue::Constant(Constant::Int("0".to_string())),
            ));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::Use(null_local),
            ));
        }
        self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Goto(merge_bb));

        self.current_block = merge_bb;
        res
    }

    pub(super) fn build_instance_method_on_local(
        &mut self,
        obj_local: Local,
        obj_ty: Ty,
        member: &pace_span::Symbol,
        args: &[pace_hir::HirCallArg],
    ) -> Local {
        if args.is_empty() && (member == "isEmpty" || member == "isNotEmpty") {
            if let Ty::Array(_, arr_len) = &obj_ty {
                if member == "len" {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::Constant(Constant::Int(arr_len.to_string())),
                    ));
                    return temp;
                }
                if member == "isEmpty" {
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::Constant(Constant::Bool(*arr_len == 0)),
                    ));
                    return temp;
                }
                if member == "isNotEmpty" {
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::Constant(Constant::Bool(*arr_len > 0)),
                    ));
                    return temp;
                }
            }
            if obj_ty == Ty::String && member == "byteLen" {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_string_byte_len".to_string(), vec![obj_local]),
                ));
                return temp;
            }
            if let Ty::Array(_, arr_len) = &obj_ty {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Int(arr_len.to_string())),
                ));
                return temp;
            }
            let len_fn = match &obj_ty {
                Ty::List(_) => Some("pace_list_len"),
                Ty::String => Some("pace_string_len"),
                Ty::StringBuilder => Some("pace_sb_len"),
                Ty::Bytes => Some("pace_bytes_len"),
                Ty::Map(_, _) => Some("pace_map_len"),
                Ty::Set(_) => Some("pace_set_len"),
                _ => None,
            };
            if let Some(fn_name) = len_fn {
                return self.build_is_empty(fn_name, obj_local, member == "isEmpty");
            }
        }
        match &obj_ty {
            Ty::String => {
                let (fn_name, ret_ty) = match member.as_str() {
                    "len" => ("pace_string_len", Ty::Int),
                    "byteLen" => ("pace_string_byte_len", Ty::Int),
                    "byteAt" => ("pace_string_byte_at", Ty::Int),
                    "bytes" => ("pace_string_bytes", Ty::List(Box::new(Ty::Int))),
                    "contains" => ("pace_string_contains", Ty::Bool),
                    "startsWith" => ("pace_string_starts_with", Ty::Bool),
                    "startsWithAt" => ("pace_string_starts_with_at", Ty::Bool),
                    "endsWith" => ("pace_string_ends_with", Ty::Bool),
                    "indexOf" => ("pace_string_index_of", Ty::Int),
                    "indexOfFrom" => ("pace_string_index_of_from", Ty::Int),
                    "lastIndexOf" => ("pace_string_last_index_of", Ty::Int),
                    "trim" => ("pace_string_trim", Ty::String),
                    "trimStart" => ("pace_string_trim_start", Ty::String),
                    "trimEnd" => ("pace_string_trim_end", Ty::String),
                    "slice" => ("pace_string_slice", Ty::String),
                    "sliceBytes" => ("pace_string_slice_bytes", Ty::String),
                    "replace" => ("pace_string_replace", Ty::String),
                    "repeat" => ("pace_string_repeat", Ty::String),
                    "padStart" => ("pace_string_pad_start", Ty::String),
                    "padEnd" => ("pace_string_pad_end", Ty::String),
                    "toLower" => ("pace_string_to_lower", Ty::String),
                    "toUpper" => ("pace_string_to_upper", Ty::String),
                    "split" => ("pace_string_split", Ty::List(Box::new(Ty::String))),
                    "lines" => ("pace_string_lines", Ty::List(Box::new(Ty::String))),
                    "toInt" => (
                        "pace_string_to_int",
                        Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                    ),
                    "toFloat" => (
                        "pace_string_to_float",
                        Ty::Result(Box::new(Ty::Float), Box::new(Ty::String)),
                    ),
                    "charAt" => ("pace_string_char_at", Ty::Optional(Box::new(Ty::String))),
                    "chars" => ("pace_string_chars", Ty::List(Box::new(Ty::String))),
                    _ => ("", Ty::Void),
                };
                let mut call_args = vec![obj_local];
                for arg in args {
                    call_args.push(self.build_expr(&arg.expr));
                }
                let temp = self.new_local(ret_ty);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall(fn_name.to_string(), call_args),
                ));
                temp
            }
            Ty::Array(_, arr_len) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Int(arr_len.to_string())),
                ));
                temp
            }
            Ty::Array(_, arr_len) if member == "isEmpty" => {
                let temp = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Bool(*arr_len == 0)),
                ));
                temp
            }
            Ty::Array(_, arr_len) if member == "isNotEmpty" => {
                let temp = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Bool(*arr_len > 0)),
                ));
                temp
            }
            Ty::List(_) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Map(_, _) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_map_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Set(_) if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_set_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::StringBuilder if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_sb_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Bytes if member == "len" => {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::BuiltinCall("pace_bytes_len".to_string(), vec![obj_local]),
                ));
                temp
            }
            Ty::Map(k_ty, v_ty) => match member.as_str() {
                "get" if !args.is_empty() => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let temp = self.new_local(Self::wrap_optional(v_ty));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::MapGet(obj_local, key_local),
                    ));
                    self.retain_if_rc(temp);
                    temp
                }
                "has" | "containsKey" if !args.is_empty() => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let key_suffix = match k_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        _ => "int",
                    };
                    let fn_name = format!("pace_map_has_{}", key_suffix);
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                    ));
                    temp
                }
                "keys" => {
                    let temp = self.new_local(Ty::List(k_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_keys".to_string(), vec![obj_local]),
                    ));
                    temp
                }
                "values" => {
                    let temp = self.new_local(Ty::List(v_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_values".to_string(), vec![obj_local]),
                    ));
                    temp
                }
                "len" => {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_len".to_string(), vec![obj_local]),
                    ));
                    temp
                }
                _ => self.new_local(Ty::Void),
            },
            Ty::List(elem_ty) => match member.as_str() {
                "len" => {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    temp
                }
                "get" if !args.is_empty() => {
                    let idx_local = self.build_expr(&args[0].expr);
                    let zero = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(zero),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let ge0 = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(ge0),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero),
                    ));
                    let lt_len = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(lt_len),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    let in_bounds = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(in_bounds),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::And, ge0, lt_len),
                    ));
                    let res = self.new_local(Self::wrap_optional(elem_ty));
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: in_bounds,
                            then_block: then_bb,
                            else_block: else_bb,
                        });
                    self.current_block = then_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    self.retain_if_rc(res);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = else_bb;
                    let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(null_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res),
                        Rvalue::Use(null_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = merge_bb;
                    res
                }
                _ => self.new_local(Ty::Void),
            },
            Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) => {
                let id = *id;
                let mut curr_id = Some(id);
                let mut resolved_method_name = None;
                while let Some(cid) = curr_id {
                    let mut tname = "";
                    for (name, &(tid, _)) in self.named_types {
                        if cid == tid {
                            tname = name;
                            break;
                        }
                    }
                    let mname = format!("{}_{}", tname, member);
                    if self.methods_env.contains_key(&mname) {
                        resolved_method_name = Some(mname);
                        break;
                    }
                    curr_id = self.class_parents.get(&cid).copied();
                }
                if let Some(global_name) = resolved_method_name {
                    let method_param_tys = match self.methods_env.get(&global_name) {
                        Some(Ty::Function(ptys, _)) if !ptys.is_empty() => ptys[1..].to_vec(),
                        _ => Vec::new(),
                    };
                    let (method_param_names, method_param_defaults) =
                        self.lookup_fn_param_info(&global_name, true);
                    let ordered_args = self.build_ordered_call_args(
                        args,
                        method_param_names.as_deref(),
                        method_param_defaults.as_deref(),
                        &method_param_tys,
                    );
                    let mut new_arg_locals = vec![obj_local];
                    new_arg_locals.extend(ordered_args);
                    let ret_ty = match self.methods_env.get(&global_name) {
                        Some(Ty::Function(_, ret)) => *ret.clone(),
                        _ => Ty::Int,
                    };
                    if matches!(obj_ty, Ty::Class(_))
                        && let Some(vtable) = self.class_vtables.get(&id)
                        && let Some(vtable_idx) = vtable.iter().position(|v| v.name == *member)
                    {
                        let temp = self.new_local(ret_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::VirtualCall(
                                vtable_idx,
                                obj_local,
                                new_arg_locals[1..].to_vec(),
                            ),
                        ));
                        return temp;
                    }
                    let temp = self.new_local(ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::GlobalCall(global_name, new_arg_locals),
                    ));
                    temp
                } else {
                    self.new_local(Ty::Void)
                }
            }
            _ => self.new_local(Ty::Void),
        }
    }

    pub(super) fn build_member_on_local(
        &mut self,
        obj_local: Local,
        obj_ty: Ty,
        member: &pace_span::Symbol,
    ) -> Local {
        if let Ty::Array(_, arr_len) = &obj_ty {
            if member == "len" {
                let temp = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Int(arr_len.to_string())),
                ));
                return temp;
            }
            if member == "isEmpty" {
                let temp = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Bool(*arr_len == 0)),
                ));
                return temp;
            }
            if member == "isNotEmpty" {
                let temp = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(temp),
                    Rvalue::Constant(Constant::Bool(*arr_len > 0)),
                ));
                return temp;
            }
        }
        if obj_ty == Ty::String && member == "byteLen" {
            let temp = self.new_local(Ty::Int);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(temp),
                Rvalue::BuiltinCall("pace_string_byte_len".to_string(), vec![obj_local]),
            ));
            return temp;
        }
        let len_fn = match &obj_ty {
            Ty::List(_) => Some("pace_list_len"),
            Ty::String => Some("pace_string_len"),
            Ty::StringBuilder => Some("pace_sb_len"),
            Ty::Bytes => Some("pace_bytes_len"),
            Ty::Map(_, _) => Some("pace_map_len"),
            Ty::Set(_) => Some("pace_set_len"),
            _ => None,
        };
        if let Some(fn_name) = len_fn {
            if member == "len" {
                let len_local = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(len_local),
                    Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                ));
                return len_local;
            }
            if member == "isEmpty" || member == "isNotEmpty" {
                return self.build_is_empty(fn_name, obj_local, member == "isEmpty");
            }
        }
        if let Ty::List(elem_ty) = &obj_ty
            && (member == "first" || member == "last")
        {
            let len_local = self.new_local(Ty::Int);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(len_local),
                Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
            ));
            let zero = self.new_local(Ty::Int);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(zero),
                Rvalue::Constant(Constant::Int("0".to_string())),
            ));
            let cond = self.new_local(Ty::Bool);
            self.push_stmt(Statement::Assign(
                Lvalue::Local(cond),
                Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, len_local, zero),
            ));
            let res = self.new_local(Self::wrap_optional(elem_ty));
            let then_bb = self.new_block();
            let else_bb = self.new_block();
            let merge_bb = self.new_block();
            self.blocks[self.current_block.0 as usize].terminator = Some(Terminator::Branch {
                cond,
                then_block: then_bb,
                else_block: else_bb,
            });
            self.current_block = then_bb;
            let idx = if member == "first" {
                zero
            } else {
                let one = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(one),
                    Rvalue::Constant(Constant::Int("1".to_string())),
                ));
                let last_idx = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(last_idx),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, len_local, one),
                ));
                last_idx
            };
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::ListGet(obj_local, idx),
            ));
            self.retain_if_rc(res);
            self.blocks[self.current_block.0 as usize].terminator =
                Some(Terminator::Goto(merge_bb));
            self.current_block = else_bb;
            let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(null_local),
                Rvalue::Constant(Constant::Int("0".to_string())),
            ));
            self.push_stmt(Statement::Assign(
                Lvalue::Local(res),
                Rvalue::Use(null_local),
            ));
            self.blocks[self.current_block.0 as usize].terminator =
                Some(Terminator::Goto(merge_bb));
            self.current_block = merge_bb;
            return res;
        }
        let field_ty = match obj_ty {
            Ty::Struct(id) => {
                let mut ft = Ty::Int;
                if let Some(fields) = self.struct_defs.get(&id) {
                    for pace_ty::ResolvedField { name: n, ty: t, .. } in fields {
                        if n == member {
                            ft = t.clone();
                            break;
                        }
                    }
                }
                ft
            }
            Ty::Class(id) | Ty::Actor(id) => {
                let mut ft = Ty::Int;
                if let Some(fields) = self.class_defs.get(&id) {
                    for pace_ty::ResolvedField { name: n, ty: t, .. } in fields {
                        if n == member {
                            ft = t.clone();
                            break;
                        }
                    }
                }
                ft
            }
            Ty::Enum(id) => {
                let mut ft = Ty::Int;
                if let Some(variants) = self.enum_defs.get(&id) {
                    for v in variants {
                        if v.name == *member {
                            ft = Ty::Enum(id);
                            break;
                        }
                    }
                }
                ft
            }
            _ => Ty::Int,
        };

        let temp = self.new_local(field_ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::FieldAccess(obj_local, member.to_string()),
        ));
        self.retain_if_rc(temp);
        temp
    }
}
