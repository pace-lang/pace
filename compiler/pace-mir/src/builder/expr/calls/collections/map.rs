use crate::mir::*;
use pace_hir::HirCallArg;
use pace_ty::Ty;

use super::super::super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    #[allow(clippy::borrowed_box)]
    pub(super) fn build_map_method_call(
        &mut self,
        obj_local: Local,
        k_ty: &Box<Ty>,
        v_ty: &Box<Ty>,
        member: &str,
        args: &[HirCallArg],
    ) -> Option<Local> {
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
        None
    }
}
