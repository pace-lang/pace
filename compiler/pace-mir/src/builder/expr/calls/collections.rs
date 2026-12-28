use crate::mir::*;
use pace_hir::HirCallArg;
use pace_ty::Ty;

use super::super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    pub(super) fn build_collection_method_call(
        &mut self,
        obj_local: Local,
        obj_ty: &Ty,
        member: &str,
        args: &[HirCallArg],
    ) -> Option<Local> {
        if let Ty::List(elem_ty) = obj_ty {
            match member {
                "__iter" => {
                    return Some(obj_local);
                }
                "len" => {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "push" | "add" => {
                    let temp = self.new_local(Ty::Void);
                    if let Some(arg0) = args.first() {
                        let prev = self.current_expected_ty.take();
                        self.current_expected_ty = Some(*elem_ty.clone());
                        let arg_local = self.build_expr(&arg0.expr);
                        self.current_expected_ty = prev;
                        let arg_local = self.coerce_to_ty(arg_local, elem_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(
                                "pace_list_push".to_string(),
                                vec![obj_local, arg_local],
                            ),
                        ));
                    }
                    return Some(temp);
                }
                "insert" => {
                    let temp = self.new_local(Ty::Void);
                    if let (Some(arg0), Some(arg1)) = (args.first(), args.get(1)) {
                        let idx_local = self.build_expr(&arg0.expr);
                        let prev = self.current_expected_ty.take();
                        self.current_expected_ty = Some(*elem_ty.clone());
                        let val_local = self.build_expr(&arg1.expr);
                        self.current_expected_ty = prev;
                        let val_local = self.coerce_to_ty(val_local, elem_ty);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(
                                "pace_list_insert".to_string(),
                                vec![obj_local, idx_local, val_local],
                            ),
                        ));
                    }
                    return Some(temp);
                }
                "removeAt" => {
                    let temp = self.new_local(*elem_ty.clone());
                    if let Some(arg0) = args.first() {
                        let idx_local = self.build_expr(&arg0.expr);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(
                                "pace_list_remove_at".to_string(),
                                vec![obj_local, idx_local],
                            ),
                        ));
                    }
                    return Some(temp);
                }
                "contains" | "indexOf" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*elem_ty.clone());
                    let val_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let is_prim_opt = matches!(
                        elem_ty.as_ref(),
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float | Ty::Bool)
                    );
                    let val_local = if is_prim_opt {
                        self.coerce_to_ty(val_local, elem_ty)
                    } else {
                        val_local
                    };
                    let suffix = match elem_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => "opt_int",
                        Ty::Optional(inner) if matches!(**inner, Ty::Float) => "opt_float",
                        Ty::Class(_)
                        | Ty::Actor(_)
                        | Ty::Future(_)
                        | Ty::List(_)
                        | Ty::Map(_, _)
                        | Ty::Set(_)
                        | Ty::StringBuilder
                        | Ty::Bytes
                        | Ty::Closure(_, _) => "ptr",
                        _ => "int",
                    };
                    let prefix = if member == "contains" {
                        "pace_list_contains_"
                    } else {
                        "pace_list_index_of_"
                    };
                    let ret_ty = if member == "contains" {
                        Ty::Bool
                    } else {
                        Ty::Int
                    };
                    let temp = self.new_local(ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            format!("{}{}", prefix, suffix),
                            vec![obj_local, val_local],
                        ),
                    ));
                    return Some(temp);
                }
                "slice" => {
                    let start_local = self.build_expr(&args[0].expr);
                    let end_local = self.build_expr(&args[1].expr);
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            "pace_list_slice".to_string(),
                            vec![obj_local, start_local, end_local],
                        ),
                    ));
                    return Some(temp);
                }
                "reversed" => {
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_reversed".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "reverse" => {
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_reverse".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "sort" => {
                    let sort_fn = match elem_ty.as_ref() {
                        Ty::Float => "pace_list_sort_float",
                        Ty::String => "pace_list_sort_str",
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                            "pace_list_sort_opt_int"
                        }
                        Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                            "pace_list_sort_opt_float"
                        }
                        _ => "pace_list_sort_int",
                    };
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(sort_fn.to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "sorted" => {
                    let cloned = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cloned),
                        Rvalue::BuiltinCall("pace_list_clone".to_string(), vec![obj_local]),
                    ));
                    let sort_fn = match elem_ty.as_ref() {
                        Ty::Float => "pace_list_sort_float",
                        Ty::String => "pace_list_sort_str",
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                            "pace_list_sort_opt_int"
                        }
                        Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                            "pace_list_sort_opt_float"
                        }
                        _ => "pace_list_sort_int",
                    };
                    let dummy = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::BuiltinCall(sort_fn.to_string(), vec![cloned]),
                    ));
                    return Some(cloned);
                }
                "clone" => {
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_clone".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "concat" => {
                    let other_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            "pace_list_concat".to_string(),
                            vec![obj_local, other_local],
                        ),
                    ));
                    return Some(temp);
                }
                "take" | "skip" => {
                    let n_local = self.build_expr(&args[0].expr);
                    let fn_name = if member == "take" {
                        "pace_list_take"
                    } else {
                        "pace_list_skip"
                    };
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local, n_local]),
                    ));
                    return Some(temp);
                }
                "chunk" => {
                    let size_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(Ty::List(Box::new(Ty::List(elem_ty.clone()))));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            "pace_list_chunk".to_string(),
                            vec![obj_local, size_local],
                        ),
                    ));
                    return Some(temp);
                }
                "lastIndexOf" => {
                    let val_local = self.build_expr(&args[0].expr);
                    let fn_name = match elem_ty.as_ref() {
                        Ty::Float => "pace_list_last_index_of_float",
                        Ty::String => "pace_list_last_index_of_str",
                        _ => "pace_list_last_index_of_int",
                    };
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local, val_local]),
                    ));
                    return Some(temp);
                }
                "sum" => {
                    let fn_name = if matches!(elem_ty.as_ref(), Ty::Float) {
                        "pace_list_sum_float"
                    } else {
                        "pace_list_sum_int"
                    };
                    let temp = self.new_local((**elem_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "min" | "max" => {
                    let is_min = member == "min";
                    let fn_name = match elem_ty.as_ref() {
                        Ty::Float => {
                            if is_min {
                                "pace_list_min_float"
                            } else {
                                "pace_list_max_float"
                            }
                        }
                        Ty::String => {
                            if is_min {
                                "pace_list_min_str"
                            } else {
                                "pace_list_max_str"
                            }
                        }
                        _ => {
                            if is_min {
                                "pace_list_min_int"
                            } else {
                                "pace_list_max_int"
                            }
                        }
                    };
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let zero_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(zero_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, len_local, zero_local),
                    ));
                    let res_ty = Self::wrap_optional(elem_ty.as_ref());
                    let res = self.new_local(res_ty.clone());
                    let some_bb = self.new_block();
                    let none_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: some_bb,
                            else_block: none_bb,
                        });

                    self.current_block = some_bb;
                    let raw_best = self.new_local((**elem_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(raw_best),
                        Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local]),
                    ));
                    let wrapped = self.coerce_to_ty(raw_best, &res_ty);
                    self.push_stmt(Statement::Assign(Lvalue::Local(res), Rvalue::Use(wrapped)));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));

                    self.current_block = none_bb;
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
                    return Some(res);
                }
                "zip" => {
                    let prev_zip_exp = self.current_expected_ty.take();
                    let other_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev_zip_exp;
                    let other_elem = match self.locals[other_local.0 as usize].clone() {
                        Ty::List(e) => *e,
                        _ => Ty::Any,
                    };
                    let len_a = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_a),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let len_b = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_b),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![other_local]),
                    ));
                    let a_lt_b = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(a_lt_b),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, len_a, len_b),
                    ));
                    let min_len = self.new_local(Ty::Int);
                    let ta = self.new_block();
                    let tb = self.new_block();
                    let after_min = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: a_lt_b,
                            then_block: ta,
                            else_block: tb,
                        });
                    self.current_block = ta;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(min_len),
                        Rvalue::Use(len_a),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(after_min));
                    self.current_block = tb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(min_len),
                        Rvalue::Use(len_b),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(after_min));
                    self.current_block = after_min;

                    let pair_list_ty = Ty::List(Box::new(Ty::Any));
                    let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                    let res_cap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_cap),
                        Rvalue::Use(min_len),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::ListNew(pair_list_ty, res_cap),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, min_len),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = body_bb;
                    let ea = self.new_local((**elem_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(ea),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    let eb = self.new_local(other_elem);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(eb),
                        Rvalue::ListGet(other_local, idx_local),
                    ));
                    let ea_any = self.coerce_to_ty(ea, &Ty::Any);
                    let eb_any = self.coerce_to_ty(eb, &Ty::Any);
                    let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                    let pcap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pcap),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pair),
                        Rvalue::ListNew(Ty::Any, pcap),
                    ));
                    let d1 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d1),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, ea_any]),
                    ));
                    let d2 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d2),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, eb_any]),
                    ));
                    let d3 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d3),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair]),
                    ));
                    self.release_and_zero_if_rc(pair);
                    self.release_and_zero_if_rc(eb_any);
                    self.release_and_zero_if_rc(ea_any);
                    let next_idx = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(next_idx),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Use(next_idx),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(res_local);
                }
                "remove" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*elem_ty.clone());
                    let val_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let is_prim_opt = matches!(
                        elem_ty.as_ref(),
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float | Ty::Bool)
                    );
                    let val_local = if is_prim_opt {
                        self.coerce_to_ty(val_local, elem_ty)
                    } else {
                        val_local
                    };
                    let idx_fn = match elem_ty.as_ref() {
                        Ty::Int | Ty::Bool => "pace_list_index_of_int",
                        Ty::Float => "pace_list_index_of_float",
                        Ty::String => "pace_list_index_of_str",
                        Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Bool) => {
                            "pace_list_index_of_opt_int"
                        }
                        Ty::Optional(inner) if matches!(**inner, Ty::Float) => {
                            "pace_list_index_of_opt_float"
                        }
                        _ => "pace_list_index_of_ptr",
                    };
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BuiltinCall(idx_fn.to_string(), vec![obj_local, val_local]),
                    ));
                    let zero = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(zero),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let found = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(found),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero),
                    ));
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: found,
                            then_block: then_bb,
                            else_block: else_bb,
                        });
                    let res = self.new_local(Ty::Bool);
                    self.current_block = then_bb;
                    let removed = self.new_local(*elem_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(removed),
                        Rvalue::BuiltinCall(
                            "pace_list_remove_at".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.release_and_zero_if_rc(removed);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res),
                        Rvalue::Constant(Constant::Bool(true)),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = else_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res),
                        Rvalue::Constant(Constant::Bool(false)),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = merge_bb;
                    return Some(res);
                }
                "toSet" => {
                    let elem_t = *elem_ty.clone();
                    let res_set = self.new_local(Ty::Set(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_set),
                        Rvalue::SetNew(elem_t.clone()),
                    ));
                    let add_fn = match &elem_t {
                        Ty::String => "pace_set_add_str",
                        Ty::Float => "pace_set_add_float",
                        Ty::Struct(_) => "pace_set_add_custom",
                        _ => "pace_set_add_int",
                    };
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = body_bb;
                    let elem_local = self.new_local(elem_t);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    self.retain_if_rc(elem_local);
                    let dummy = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::BuiltinCall(add_fn.to_string(), vec![res_set, elem_local]),
                    ));
                    self.release_and_zero_if_rc(elem_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(res_set);
                }
                "removeWhere" => {
                    let elem_t = *elem_ty.clone();
                    let fn_local = self.build_expr(&args[0].expr);
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let zero_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(zero_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, len_local, one_local),
                    ));
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let rm_bb = self.new_block();
                    let step_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = body_bb;
                    let elem_local = self.new_local(elem_t.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    self.retain_if_rc(elem_local);
                    let pred = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pred),
                        Rvalue::Call(fn_local, vec![elem_local]),
                    ));
                    self.release_and_zero_if_rc(elem_local);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: pred,
                            then_block: rm_bb,
                            else_block: step_bb,
                        });
                    self.current_block = rm_bb;
                    let removed = self.new_local(elem_t);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(removed),
                        Rvalue::BuiltinCall(
                            "pace_list_remove_at".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.release_and_zero_if_rc(removed);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(step_bb));
                    self.current_block = step_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, idx_local, one_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(self.new_local(Ty::Void));
                }
                "sortBy" => {
                    let elem_t = *elem_ty.clone();
                    let fn_local = self.build_expr(&args[0].expr);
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
                    let one = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let i_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(i_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let outer_cond_bb = self.new_block();
                    let outer_body_bb = self.new_block();
                    let inner_cond_bb = self.new_block();
                    let inner_body_bb = self.new_block();
                    let swap_bb = self.new_block();
                    let outer_step_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(outer_cond_bb));
                    self.current_block = outer_cond_bb;
                    let ocond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(ocond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, i_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: ocond,
                            then_block: outer_body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = outer_body_bb;
                    let j_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(j_local),
                        Rvalue::Use(i_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(inner_cond_bb));
                    self.current_block = inner_cond_bb;
                    let j_gt_0 = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(j_gt_0),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, j_local, zero),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: j_gt_0,
                            then_block: inner_body_bb,
                            else_block: outer_step_bb,
                        });
                    self.current_block = inner_body_bb;
                    let j_prev = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(j_prev),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Sub, j_local, one),
                    ));
                    let a_local = self.new_local(elem_t.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(a_local),
                        Rvalue::ListGet(obj_local, j_prev),
                    ));
                    self.retain_if_rc(a_local);
                    let b_local = self.new_local(elem_t);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(b_local),
                        Rvalue::ListGet(obj_local, j_local),
                    ));
                    self.retain_if_rc(b_local);
                    let cmp_res = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cmp_res),
                        Rvalue::Call(fn_local, vec![a_local, b_local]),
                    ));
                    let should_swap = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(should_swap),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Gt, cmp_res, zero),
                    ));
                    let no_swap_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: should_swap,
                            then_block: swap_bb,
                            else_block: no_swap_bb,
                        });
                    self.current_block = swap_bb;
                    let d1 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d1),
                        Rvalue::ListSet(obj_local, j_prev, b_local),
                    ));
                    let d2 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d2),
                        Rvalue::ListSet(obj_local, j_local, a_local),
                    ));
                    self.release_and_zero_if_rc(a_local);
                    self.release_and_zero_if_rc(b_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(j_local),
                        Rvalue::Use(j_prev),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(inner_cond_bb));
                    self.current_block = no_swap_bb;
                    self.release_and_zero_if_rc(a_local);
                    self.release_and_zero_if_rc(b_local);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(outer_step_bb));
                    self.current_block = outer_step_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(i_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, i_local, one),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(outer_cond_bb));
                    self.current_block = done_bb;
                    return Some(self.new_local(Ty::Void));
                }
                "join" => {
                    let sep_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(Ty::String);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            "pace_list_join".to_string(),
                            vec![obj_local, sep_local],
                        ),
                    ));
                    return Some(temp);
                }
                "enumerate" if args.is_empty() => {
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let pair_list_ty = Ty::List(Box::new(Ty::Any));
                    let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                    let res_cap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_cap),
                        Rvalue::Use(len_local),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::ListNew(pair_list_ty, res_cap),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = body_bb;
                    let elem_val = self.new_local((**elem_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_val),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    let idx_any = self.coerce_to_ty(idx_local, &Ty::Any);
                    let val_any = self.coerce_to_ty(elem_val, &Ty::Any);
                    let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                    let pcap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pcap),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pair),
                        Rvalue::ListNew(Ty::Any, pcap),
                    ));
                    let d1 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d1),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, idx_any]),
                    ));
                    let d2 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d2),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, val_any]),
                    ));
                    let d3 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d3),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair]),
                    ));
                    self.release_and_zero_if_rc(pair);
                    self.release_and_zero_if_rc(val_any);
                    self.release_and_zero_if_rc(idx_any);
                    let next_idx = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(next_idx),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Use(next_idx),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(res_local);
                }
                "forEach" | "enumerate" | "map" | "flatMap" | "filter" | "find" | "any"
                | "every" | "reduce" => {
                    let elem_t = *elem_ty.clone();
                    let (init_local, fn_local) = if member == "reduce" {
                        (
                            Some(self.build_expr(&args[0].expr)),
                            self.build_expr(&args[1].expr),
                        )
                    } else {
                        (None, self.build_expr(&args[0].expr))
                    };
                    let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                        Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                        _ => Ty::Int,
                    };

                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));

                    // Initialize accumulator / result
                    let res_local = match member {
                        "forEach" | "enumerate" => self.new_local(Ty::Void),
                        "flatMap" => {
                            let inner_elem = match &fn_ret_ty {
                                Ty::List(inner) => *inner.clone(),
                                _ => Ty::Int,
                            };
                            let l = self.new_local(Ty::List(Box::new(inner_elem.clone())));
                            let cap = self.new_local(Ty::Int);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(cap),
                                Rvalue::Constant(Constant::Int("4".to_string())),
                            ));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::ListNew(inner_elem, cap),
                            ));
                            l
                        }
                        "map" => {
                            let l = self.new_local(Ty::List(Box::new(fn_ret_ty.clone())));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::ListNew(fn_ret_ty.clone(), len_local),
                            ));
                            l
                        }
                        "filter" => {
                            let l = self.new_local(Ty::List(Box::new(elem_t.clone())));
                            let cap = self.new_local(Ty::Int);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(cap),
                                Rvalue::Constant(Constant::Int("4".to_string())),
                            ));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::ListNew(elem_t.clone(), cap),
                            ));
                            l
                        }
                        "find" => {
                            let null_local = self.new_local(Ty::Optional(Box::new(Ty::Void)));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(null_local),
                                Rvalue::Constant(Constant::Int("0".to_string())),
                            ));
                            let l = self.new_local(Ty::Optional(Box::new(elem_t.clone())));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Use(null_local),
                            ));
                            l
                        }
                        "any" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            l
                        }
                        "every" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            l
                        }
                        "reduce" => {
                            let Some(init_l) = init_local else {
                                eprintln!("ICE: missing init_local in List.reduce");
                                return Some(self.new_local(Ty::Any));
                            };
                            let init_ty = self.locals[init_l.0 as usize].clone();
                            let l = self.new_local(init_ty);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Use(init_l),
                            ));
                            self.retain_if_rc(l);
                            l
                        }
                        other => {
                            eprintln!("ICE: unexpected List combinator '{}'", other);
                            return Some(self.new_local(Ty::Any));
                        }
                    };

                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let step_bb = self.new_block();
                    let done_bb = self.new_block();

                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));

                    self.current_block = cond_bb;
                    let loop_cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(loop_cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: loop_cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });

                    self.current_block = body_bb;
                    let elem_local = self.new_local(elem_t.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::ListGet(obj_local, idx_local),
                    ));
                    self.retain_if_rc(elem_local);
                    let call_args = if member == "reduce" {
                        vec![res_local, elem_local]
                    } else if member == "enumerate" {
                        vec![idx_local, elem_local]
                    } else {
                        vec![elem_local]
                    };
                    let call_res = self.new_local(fn_ret_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(call_res),
                        Rvalue::Call(fn_local, call_args),
                    ));

                    match member {
                        "forEach" | "enumerate" => {
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "flatMap" => {
                            let inner_elem = match &fn_ret_ty {
                                Ty::List(inner) => *inner.clone(),
                                _ => Ty::Int,
                            };
                            let sub_len = self.new_local(Ty::Int);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(sub_len),
                                Rvalue::BuiltinCall("pace_list_len".to_string(), vec![call_res]),
                            ));
                            let sub_idx = self.new_local(Ty::Int);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(sub_idx),
                                Rvalue::Constant(Constant::Int("0".to_string())),
                            ));
                            let sub_cond_bb = self.new_block();
                            let sub_body_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(sub_cond_bb));
                            self.current_block = sub_cond_bb;
                            let scond = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(scond),
                                Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, sub_idx, sub_len),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: scond,
                                    then_block: sub_body_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = sub_body_bb;
                            let sub_elem = self.new_local(inner_elem);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(sub_elem),
                                Rvalue::ListGet(call_res, sub_idx),
                            ));
                            self.retain_if_rc(sub_elem);
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    "pace_list_push".to_string(),
                                    vec![res_local, sub_elem],
                                ),
                            ));
                            self.release_and_zero_if_rc(sub_elem);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(sub_idx),
                                Rvalue::BinaryOp(pace_ast::BinaryOp::Add, sub_idx, one_local),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(sub_cond_bb));
                        }
                        "map" => {
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    "pace_list_push".to_string(),
                                    vec![res_local, call_res],
                                ),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "filter" => {
                            let push_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: push_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = push_bb;
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    "pace_list_push".to_string(),
                                    vec![res_local, elem_local],
                                ),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "find" => {
                            let hit_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: hit_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = hit_bb;
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Use(elem_local),
                            ));
                            self.retain_if_rc(res_local);
                            self.release_and_zero_if_rc(elem_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        "any" => {
                            let hit_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: hit_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = hit_bb;
                            self.release_and_zero_if_rc(elem_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        "every" => {
                            let miss_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: step_bb,
                                    else_block: miss_bb,
                                });
                            self.current_block = miss_bb;
                            self.release_and_zero_if_rc(elem_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        "reduce" => {
                            self.release_and_zero_if_rc(res_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Use(call_res),
                            ));
                            self.retain_if_rc(res_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        other => {
                            eprintln!("ICE: unexpected List combinator step '{}'", other);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                    }

                    self.current_block = step_bb;
                    self.release_and_zero_if_rc(call_res);
                    self.release_and_zero_if_rc(elem_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));

                    self.current_block = done_bb;
                    return Some(res_local);
                }
                "pop" => {
                    let temp = self.new_local(Self::wrap_optional(elem_ty));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_pop".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "clear" => {
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_list_clear".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "get" => {
                    let idx_local = self.build_expr(&args[0].expr);
                    let zero = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(zero),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let non_neg = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(non_neg),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, idx_local, zero),
                    ));
                    let res = self.new_local(Self::wrap_optional(elem_ty));
                    let upper_bb = self.new_block();
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: non_neg,
                            then_block: upper_bb,
                            else_block: else_bb,
                        });
                    self.current_block = upper_bb;
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![obj_local]),
                    ));
                    let in_upper = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(in_upper),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: in_upper,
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
                    return Some(res);
                }
                "set" => {
                    let idx_local = self.build_expr(&args[0].expr);
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*elem_ty.clone());
                    let val_local = self.build_expr(&args[1].expr);
                    self.current_expected_ty = prev;
                    let val_local = self.coerce_to_ty(val_local, elem_ty);
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::ListSet(obj_local, idx_local, val_local),
                    ));
                    return Some(temp);
                }
                _ => {}
            }
        } else if let Ty::Map(k_ty, v_ty) = obj_ty {
            match member {
                "__iter" | "keys" => {
                    let temp = self.new_local(Ty::List(k_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_keys".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "len" => {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_len".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "has" | "containsKey" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let key_suffix = match k_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        Ty::Struct(_) => "custom",
                        _ => "int",
                    };
                    let fn_name = format!("pace_map_has_{}", key_suffix);
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                    ));
                    return Some(temp);
                }
                "getOrDefault" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = Some(*v_ty.clone());
                    let def_local = self.build_expr(&args[1].expr);
                    self.current_expected_ty = prev;

                    let key_suffix = match k_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        Ty::Struct(_) => "custom",
                        _ => "int",
                    };
                    let has_fn = format!("pace_map_has_{}", key_suffix);
                    let has_local = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(has_local),
                        Rvalue::BuiltinCall(has_fn, vec![obj_local, key_local]),
                    ));
                    let res_local = self.new_local(*v_ty.clone());
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: has_local,
                            then_block: then_bb,
                            else_block: else_bb,
                        });
                    self.current_block = then_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::MapGet(obj_local, key_local),
                    ));
                    self.retain_if_rc(res_local);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = else_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::Use(def_local),
                    ));
                    self.retain_if_rc(res_local);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = merge_bb;
                    return Some(res_local);
                }
                "getOrPut" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let fn_local = self.build_expr(&args[1].expr);

                    let key_suffix = match k_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        Ty::Struct(_) => "custom",
                        _ => "int",
                    };
                    let has_fn = format!("pace_map_has_{}", key_suffix);
                    let has_local = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(has_local),
                        Rvalue::BuiltinCall(has_fn, vec![obj_local, key_local]),
                    ));
                    let res_local = self.new_local(*v_ty.clone());
                    let then_bb = self.new_block();
                    let else_bb = self.new_block();
                    let merge_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: has_local,
                            then_block: then_bb,
                            else_block: else_bb,
                        });
                    self.current_block = then_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::MapGet(obj_local, key_local),
                    ));
                    self.retain_if_rc(res_local);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = else_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::Call(fn_local, vec![]),
                    ));
                    let dummy = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(dummy),
                        Rvalue::MapSet(obj_local, key_local, res_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(merge_bb));
                    self.current_block = merge_bb;
                    return Some(res_local);
                }
                "values" => {
                    let temp = self.new_local(Ty::List(v_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_values".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "clone" => {
                    let temp = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_clone".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "merge" => {
                    let other_local = self.build_expr(&args[0].expr);
                    let temp = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(
                            "pace_map_merge".to_string(),
                            vec![obj_local, other_local],
                        ),
                    ));
                    return Some(temp);
                }
                "entries" => {
                    let pair_list_ty = Ty::List(Box::new(Ty::Any));
                    let res_local = self.new_local(Ty::List(Box::new(pair_list_ty.clone())));
                    let res_cap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_cap),
                        Rvalue::Constant(Constant::Int("4".to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(res_local),
                        Rvalue::ListNew(pair_list_ty, res_cap),
                    ));
                    let cap_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cap_local),
                        Rvalue::BuiltinCall("pace_map_capacity".to_string(), vec![obj_local]),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let cond_bb = self.new_block();
                    let check_occ_bb = self.new_block();
                    let body_bb = self.new_block();
                    let step_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, cap_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: check_occ_bb,
                            else_block: done_bb,
                        });
                    self.current_block = check_occ_bb;
                    let occ = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(occ),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_occupied".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: occ,
                            then_block: body_bb,
                            else_block: step_bb,
                        });
                    self.current_block = body_bb;
                    let kl = self.new_local((**k_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(kl),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_key".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    let vl = self.new_local((**v_ty).clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(vl),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_val".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    let ka = self.coerce_to_ty(kl, &Ty::Any);
                    let va = self.coerce_to_ty(vl, &Ty::Any);
                    let pair = self.new_local(Ty::List(Box::new(Ty::Any)));
                    let pcap = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pcap),
                        Rvalue::Constant(Constant::Int("2".to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(pair),
                        Rvalue::ListNew(Ty::Any, pcap),
                    ));
                    let d1 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d1),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, ka]),
                    ));
                    let d2 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d2),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![pair, va]),
                    ));
                    let d3 = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(d3),
                        Rvalue::BuiltinCall("pace_list_push".to_string(), vec![res_local, pair]),
                    ));
                    self.release_and_zero_if_rc(pair);
                    self.release_and_zero_if_rc(va);
                    self.release_and_zero_if_rc(ka);
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(step_bb));
                    self.current_block = step_bb;
                    let next_idx = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(next_idx),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Use(next_idx),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(res_local);
                }
                "forEach" | "filter" | "mapValues" | "mapKeys" | "any" | "every" => {
                    let fn_local = self.build_expr(&args[0].expr);
                    let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                        Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                        _ => Ty::Void,
                    };
                    let res_local = match member {
                        "forEach" => self.new_local(Ty::Void),
                        "filter" => {
                            let l = self.new_local(Ty::Map(k_ty.clone(), v_ty.clone()));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::MapNew(*k_ty.clone(), *v_ty.clone()),
                            ));
                            l
                        }
                        "mapValues" => {
                            let l =
                                self.new_local(Ty::Map(k_ty.clone(), Box::new(fn_ret_ty.clone())));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::MapNew(*k_ty.clone(), fn_ret_ty.clone()),
                            ));
                            l
                        }
                        "mapKeys" => {
                            let l =
                                self.new_local(Ty::Map(Box::new(fn_ret_ty.clone()), v_ty.clone()));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::MapNew(fn_ret_ty.clone(), *v_ty.clone()),
                            ));
                            l
                        }
                        "any" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            l
                        }
                        "every" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            l
                        }
                        other => {
                            eprintln!("ICE: unexpected Map combinator '{}'", other);
                            return Some(self.new_local(Ty::Any));
                        }
                    };
                    let cap_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cap_local),
                        Rvalue::BuiltinCall("pace_map_capacity".to_string(), vec![obj_local]),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let cond_bb = self.new_block();
                    let check_bb = self.new_block();
                    let body_bb = self.new_block();
                    let step_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, cap_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: check_bb,
                            else_block: done_bb,
                        });
                    self.current_block = check_bb;
                    let occ = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(occ),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_occupied".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond: occ,
                            then_block: body_bb,
                            else_block: step_bb,
                        });
                    self.current_block = body_bb;
                    let k_local = self.new_local(*k_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(k_local),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_key".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.retain_if_rc(k_local);
                    let v_local = self.new_local(*v_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(v_local),
                        Rvalue::BuiltinCall(
                            "pace_map_bucket_val".to_string(),
                            vec![obj_local, idx_local],
                        ),
                    ));
                    self.retain_if_rc(v_local);
                    let call_res = self.new_local(fn_ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(call_res),
                        Rvalue::Call(fn_local, vec![k_local, v_local]),
                    ));
                    match member {
                        "forEach" => {
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "filter" => {
                            let put_bb = self.new_block();
                            let skip_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: put_bb,
                                    else_block: skip_bb,
                                });
                            self.current_block = put_bb;
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::MapSet(res_local, k_local, v_local),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(skip_bb));
                            self.current_block = skip_bb;
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "mapValues" => {
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::MapSet(res_local, k_local, call_res),
                            ));
                            self.release_and_zero_if_rc(call_res);
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "mapKeys" => {
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::MapSet(res_local, call_res, v_local),
                            ));
                            self.release_and_zero_if_rc(call_res);
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "any" => {
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            let hit_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: hit_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = hit_bb;
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        "every" => {
                            self.release_and_zero_if_rc(v_local);
                            self.release_and_zero_if_rc(k_local);
                            let miss_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: step_bb,
                                    else_block: miss_bb,
                                });
                            self.current_block = miss_bb;
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        other => {
                            eprintln!("ICE: unexpected Map combinator step '{}'", other);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                    }
                    self.current_block = step_bb;
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    return Some(res_local);
                }
                "remove" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let key_suffix = match k_ty.as_ref() {
                        Ty::String => "str",
                        Ty::Float => "float",
                        Ty::Struct(_) => "custom",
                        _ => "int",
                    };
                    let fn_name = format!("pace_map_remove_{}", key_suffix);
                    let temp = self.new_local(Self::wrap_optional(v_ty));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                    ));
                    return Some(temp);
                }
                "clear" => {
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_map_clear".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "get" => {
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
                    return Some(temp);
                }
                "set" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*k_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = Some(*v_ty.clone());
                    let val_local = self.build_expr(&args[1].expr);
                    self.current_expected_ty = prev;
                    let val_local = self.coerce_to_ty(val_local, v_ty);
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::MapSet(obj_local, key_local, val_local),
                    ));
                    return Some(temp);
                }
                _ => {}
            }
        } else if let Ty::Set(elem_ty) = obj_ty {
            let is_str = matches!(**elem_ty, Ty::String);
            match member {
                "len" => {
                    let temp = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_set_len".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "add" | "has" | "contains" | "remove" => {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(*elem_ty.clone());
                    let key_local = self.build_expr(&args[0].expr);
                    self.current_expected_ty = prev;
                    let base = match member {
                        "add" => "pace_set_add_",
                        "remove" => "pace_set_remove_",
                        _ => "pace_set_has_",
                    };
                    let suffix = if is_str {
                        "str"
                    } else if matches!(elem_ty.as_ref(), Ty::Float) {
                        "float"
                    } else if matches!(elem_ty.as_ref(), Ty::Struct(_)) {
                        "custom"
                    } else {
                        "int"
                    };
                    let fn_name = format!("{}{}", base, suffix);
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name, vec![obj_local, key_local]),
                    ));
                    return Some(temp);
                }
                "clear" => {
                    let temp = self.new_local(Ty::Void);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_set_clear".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "toList" | "__iter" => {
                    let temp = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_set_to_list".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "clone" => {
                    let temp = self.new_local(Ty::Set(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall("pace_set_clone".to_string(), vec![obj_local]),
                    ));
                    return Some(temp);
                }
                "addAll" => {
                    let arg_local = self.build_expr(&args[0].expr);
                    let arg_ty = self.locals[arg_local.0 as usize].clone();
                    let temp = self.new_local(Ty::Void);
                    if matches!(arg_ty, Ty::Set(_)) {
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(
                                "pace_set_add_all_set".to_string(),
                                vec![obj_local, arg_local],
                            ),
                        ));
                    } else {
                        let kind_val = match elem_ty.as_ref() {
                            Ty::String => "1",
                            Ty::Float => "2",
                            _ => "0",
                        };
                        let kind_local = self.new_local(Ty::Int);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(kind_local),
                            Rvalue::Constant(Constant::Int(kind_val.to_string())),
                        ));
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::BuiltinCall(
                                "pace_set_add_all_list".to_string(),
                                vec![obj_local, arg_local, kind_local],
                            ),
                        ));
                    }
                    return Some(temp);
                }
                "union" | "intersection" | "difference" | "symmetricDifference" => {
                    let other_local = self.build_expr(&args[0].expr);
                    let fn_name = if member == "symmetricDifference" {
                        "pace_set_symmetric_difference".to_string()
                    } else {
                        format!("pace_set_{}", member)
                    };
                    let temp = self.new_local(Ty::Set(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name, vec![obj_local, other_local]),
                    ));
                    return Some(temp);
                }
                "isSubsetOf" | "isSupersetOf" | "isDisjointWith" => {
                    let other_local = self.build_expr(&args[0].expr);
                    let fn_name = match member {
                        "isSubsetOf" => "pace_set_is_subset",
                        "isSupersetOf" => "pace_set_is_superset",
                        _ => "pace_set_is_disjoint",
                    };
                    let temp = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(temp),
                        Rvalue::BuiltinCall(fn_name.to_string(), vec![obj_local, other_local]),
                    ));
                    return Some(temp);
                }
                "forEach" | "map" | "filter" | "any" | "every" => {
                    let elem_t = *elem_ty.clone();
                    let fn_local = self.build_expr(&args[0].expr);
                    let fn_ret_ty = match &self.locals[fn_local.0 as usize] {
                        Ty::Closure(_, r) | Ty::Function(_, r) => *r.clone(),
                        _ => Ty::Void,
                    };
                    let list_local = self.new_local(Ty::List(elem_ty.clone()));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(list_local),
                        Rvalue::BuiltinCall("pace_set_to_list".to_string(), vec![obj_local]),
                    ));
                    let len_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(len_local),
                        Rvalue::BuiltinCall("pace_list_len".to_string(), vec![list_local]),
                    ));
                    let idx_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::Constant(Constant::Int("0".to_string())),
                    ));
                    let one_local = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(one_local),
                        Rvalue::Constant(Constant::Int("1".to_string())),
                    ));
                    let res_local = match member {
                        "forEach" => self.new_local(Ty::Void),
                        "map" => {
                            let l = self.new_local(Ty::List(Box::new(fn_ret_ty.clone())));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::ListNew(fn_ret_ty.clone(), len_local),
                            ));
                            l
                        }
                        "filter" => {
                            let l = self.new_local(Ty::Set(elem_ty.clone()));
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::SetNew(elem_t.clone()),
                            ));
                            l
                        }
                        "any" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            l
                        }
                        "every" => {
                            let l = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(l),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            l
                        }
                        other => {
                            eprintln!("ICE: unexpected Set combinator '{}'", other);
                            return Some(self.new_local(Ty::Any));
                        }
                    };
                    let cond_bb = self.new_block();
                    let body_bb = self.new_block();
                    let step_bb = self.new_block();
                    let done_bb = self.new_block();
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = cond_bb;
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Lt, idx_local, len_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Branch {
                            cond,
                            then_block: body_bb,
                            else_block: done_bb,
                        });
                    self.current_block = body_bb;
                    let elem_local = self.new_local(elem_t.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::ListGet(list_local, idx_local),
                    ));
                    self.retain_if_rc(elem_local);
                    let call_res = self.new_local(fn_ret_ty);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(call_res),
                        Rvalue::Call(fn_local, vec![elem_local]),
                    ));
                    match member {
                        "forEach" => {
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "map" => {
                            let dummy = self.new_local(Ty::Void);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    "pace_list_push".to_string(),
                                    vec![res_local, call_res],
                                ),
                            ));
                            self.release_and_zero_if_rc(call_res);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "filter" => {
                            let add_fn = match &elem_t {
                                Ty::String => "pace_set_add_str",
                                Ty::Float => "pace_set_add_float",
                                Ty::Struct(_) => "pace_set_add_custom",
                                _ => "pace_set_add_int",
                            };
                            let add_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: add_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = add_bb;
                            let dummy = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(dummy),
                                Rvalue::BuiltinCall(
                                    add_fn.to_string(),
                                    vec![res_local, elem_local],
                                ),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                        "any" => {
                            let hit_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: hit_bb,
                                    else_block: step_bb,
                                });
                            self.current_block = hit_bb;
                            self.release_and_zero_if_rc(elem_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(true)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        "every" => {
                            let miss_bb = self.new_block();
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Branch {
                                    cond: call_res,
                                    then_block: step_bb,
                                    else_block: miss_bb,
                                });
                            self.current_block = miss_bb;
                            self.release_and_zero_if_rc(elem_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(res_local),
                                Rvalue::Constant(Constant::Bool(false)),
                            ));
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(done_bb));
                        }
                        other => {
                            eprintln!("ICE: unexpected Set combinator step '{}'", other);
                            self.blocks[self.current_block.0 as usize].terminator =
                                Some(Terminator::Goto(step_bb));
                        }
                    }
                    self.current_block = step_bb;
                    self.release_and_zero_if_rc(elem_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(idx_local),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::Add, idx_local, one_local),
                    ));
                    self.blocks[self.current_block.0 as usize].terminator =
                        Some(Terminator::Goto(cond_bb));
                    self.current_block = done_bb;
                    self.release_and_zero_if_rc(list_local);
                    return Some(res_local);
                }
                _ => {}
            }
        }
        None
    }
}
