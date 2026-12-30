use crate::mir::*;
use pace_hir::HirCallArg;
use pace_ty::Ty;

use super::super::super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    #[allow(clippy::borrowed_box)]
    pub(super) fn build_set_method_call(
        &mut self,
        obj_local: Local,
        elem_ty: &Box<Ty>,
        member: &str,
        args: &[HirCallArg],
    ) -> Option<Local> {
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
        None
    }
}
