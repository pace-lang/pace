use crate::mir::*;
use pace_hir::Expr;
use pace_ty::Ty;

use super::super::MirBuilder;

impl<'a> MirBuilder<'a> {
    pub(super) fn build_match_pattern_cond(
        &mut self,
        subject_local: Local,
        subject_ty: &Ty,
        pattern: &pace_hir::Pattern,
        tag_local: Option<Local>,
    ) -> Option<Local> {
        match pattern {
            pace_hir::Pattern::CatchAll(_) => None,
            pace_hir::Pattern::Ident(_, name, _) => {
                if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(tag) = variants.iter().position(|v| v.name == *name)
                    && let Some(tl) = tag_local
                {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(tag.to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, tl, c),
                    ));
                    Some(cond)
                } else if matches!(subject_ty, Ty::Optional(_)) {
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::OptionIsSome(subject_local),
                    ));
                    Some(cond)
                } else {
                    None
                }
            }
            pace_hir::Pattern::Null(_) => {
                let is_some = self.new_local(Ty::Bool);
                let is_null = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(is_some),
                    Rvalue::OptionIsSome(subject_local),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(is_null),
                    Rvalue::UnaryOp(pace_ast::UnaryOp::Not, is_some),
                ));
                Some(is_null)
            }
            pace_hir::Pattern::BoolLiteral(b, _) => {
                let c = self.new_local(Ty::Bool);
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(c),
                    Rvalue::Constant(Constant::Bool(*b)),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cond),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                ));
                Some(cond)
            }
            pace_hir::Pattern::Range {
                start,
                end,
                inclusive,
                ..
            } => {
                let (val_local, opt_some) = if let Ty::Optional(_) = subject_ty {
                    let is_some = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(is_some),
                        Rvalue::OptionIsSome(subject_local),
                    ));
                    let unwrapped = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(unwrapped),
                        Rvalue::Use(subject_local),
                    ));
                    (unwrapped, Some(is_some))
                } else {
                    (subject_local, None)
                };
                let lo = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(lo),
                    Rvalue::Constant(Constant::Int(start.clone())),
                ));
                let hi = self.new_local(Ty::Int);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(hi),
                    Rvalue::Constant(Constant::Int(end.clone())),
                ));
                let ge = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(ge),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::GtEq, val_local, lo),
                ));
                let upper_op = if *inclusive {
                    pace_ast::BinaryOp::LtEq
                } else {
                    pace_ast::BinaryOp::Lt
                };
                let le = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(le),
                    Rvalue::BinaryOp(upper_op, val_local, hi),
                ));
                let in_range = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(in_range),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::And, ge, le),
                ));
                if let Some(is_some) = opt_some {
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::And, is_some, in_range),
                    ));
                    Some(cond)
                } else {
                    Some(in_range)
                }
            }
            pace_hir::Pattern::Tuple(pats, _) => {
                let field_tys: Vec<Ty> = if let Ty::Struct(sid) = subject_ty
                    && let Some(fields) = self.struct_defs.get(sid)
                {
                    fields.iter().map(|f| f.ty.clone()).collect()
                } else {
                    return None;
                };
                let mut acc: Option<Local> = None;
                for (i, p) in pats.iter().enumerate() {
                    if i >= field_tys.len() {
                        break;
                    }
                    let elem_local = self.new_local(field_tys[i].clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::FieldAccess(subject_local, format!("_{}", i)),
                    ));
                    if let Some(sub) =
                        self.build_match_pattern_cond(elem_local, &field_tys[i], p, None)
                    {
                        acc = Some(match acc {
                            None => sub,
                            Some(prev) => {
                                let combined = self.new_local(Ty::Bool);
                                self.push_stmt(Statement::Assign(
                                    Lvalue::Local(combined),
                                    Rvalue::BinaryOp(pace_ast::BinaryOp::And, prev, sub),
                                ));
                                combined
                            }
                        });
                    }
                }
                acc
            }
            pace_hir::Pattern::IntLiteral(v, _) => {
                if let Ty::Optional(_) = subject_ty {
                    let is_some = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(is_some),
                        Rvalue::OptionIsSome(subject_local),
                    ));
                    let unwrapped = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(unwrapped),
                        Rvalue::Use(subject_local),
                    ));
                    let c = self.new_local(Ty::Int);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(v.clone())),
                    ));
                    let eq = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(eq),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, unwrapped, c),
                    ));
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::And, is_some, eq),
                    ));
                    Some(cond)
                } else {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(v.clone())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                    ));
                    Some(cond)
                }
            }
            pace_hir::Pattern::StringLiteral(s, _) => {
                let c = self.new_local(Ty::String);
                let cond = self.new_local(Ty::Bool);
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(c),
                    Rvalue::Constant(Constant::String(s.clone())),
                ));
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cond),
                    Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, subject_local, c),
                ));
                Some(cond)
            }
            pace_hir::Pattern::Variant { name, .. } => {
                if matches!(subject_ty, Ty::Result(_, _)) {
                    let is_ok = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(is_ok),
                        Rvalue::ResultIsOk(subject_local),
                    ));
                    if name.as_str() == "ok" {
                        Some(is_ok)
                    } else {
                        let is_err = self.new_local(Ty::Bool);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(is_err),
                            Rvalue::UnaryOp(pace_ast::UnaryOp::Not, is_ok),
                        ));
                        Some(is_err)
                    }
                } else if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(tag) = variants.iter().position(|v| v.name == *name)
                    && let Some(tl) = tag_local
                {
                    let c = self.new_local(Ty::Int);
                    let cond = self.new_local(Ty::Bool);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(c),
                        Rvalue::Constant(Constant::Int(tag.to_string())),
                    ));
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cond),
                        Rvalue::BinaryOp(pace_ast::BinaryOp::EqEq, tl, c),
                    ));
                    Some(cond)
                } else {
                    None
                }
            }
            pace_hir::Pattern::Or(pats, _) => {
                let mut acc: Option<Local> = None;
                for p in pats {
                    let sub =
                        self.build_match_pattern_cond(subject_local, subject_ty, p, tag_local)?;
                    acc = Some(match acc {
                        None => sub,
                        Some(prev) => {
                            let combined = self.new_local(Ty::Bool);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(combined),
                                Rvalue::BinaryOp(pace_ast::BinaryOp::Or, prev, sub),
                            ));
                            combined
                        }
                    });
                }
                acc
            }
        }
    }

    pub(super) fn bind_match_pattern_vars(
        &mut self,
        subject_local: Local,
        subject_ty: &Ty,
        pattern: &pace_hir::Pattern,
    ) {
        match pattern {
            pace_hir::Pattern::Ident(id, name, _) => {
                let is_enum_variant = if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                {
                    variants.iter().any(|v| v.name == *name)
                } else {
                    false
                };
                if !is_enum_variant {
                    let bind_ty = if let Ty::Optional(inner) = subject_ty {
                        (**inner).clone()
                    } else {
                        subject_ty.clone()
                    };
                    let f_local = self.new_local(bind_ty);
                    self.hir_to_local.insert(*id, f_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(f_local),
                        Rvalue::Use(subject_local),
                    ));
                    self.retain_if_rc(f_local);
                }
            }
            pace_hir::Pattern::Variant {
                name,
                fields: Some(pfields),
                ..
            } => {
                if let Ty::Result(ok_ty, err_ty) = subject_ty {
                    if !pfields.is_empty() {
                        let (pf_id, _, _) = pfields[0];
                        let (fty, rval) = if name.as_str() == "ok" {
                            ((**ok_ty).clone(), Rvalue::ResultOk(subject_local))
                        } else {
                            ((**err_ty).clone(), Rvalue::ResultErr(subject_local))
                        };
                        let f_local = self.new_local(fty);
                        self.hir_to_local.insert(pf_id, f_local);
                        self.push_stmt(Statement::Assign(Lvalue::Local(f_local), rval));
                        self.retain_if_rc(f_local);
                    }
                } else if let Ty::Enum(enum_id) = subject_ty
                    && let Some(variants) = self.enum_defs.get(enum_id)
                    && let Some(v) = variants.iter().find(|v| v.name == *name)
                    && let Some(vfields) = &v.fields
                {
                    for (i, (pf_id, _, _)) in pfields.iter().enumerate() {
                        if i < vfields.len() {
                            let fty = self.local_types.get(pf_id).unwrap_or(&Ty::Int).clone();
                            let f_local = self.new_local(fty);
                            self.hir_to_local.insert(*pf_id, f_local);
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(f_local),
                                Rvalue::EnumFieldAccess(
                                    subject_local,
                                    name.to_string(),
                                    vfields[i].0.to_string(),
                                ),
                            ));
                            self.retain_if_rc(f_local);
                        }
                    }
                }
            }
            pace_hir::Pattern::Tuple(pats, _) => {
                let field_tys: Vec<Ty> = if let Ty::Struct(sid) = subject_ty
                    && let Some(fields) = self.struct_defs.get(sid)
                {
                    fields.iter().map(|f| f.ty.clone()).collect()
                } else {
                    return;
                };
                for (i, p) in pats.iter().enumerate() {
                    if i >= field_tys.len() {
                        break;
                    }
                    let elem_local = self.new_local(field_tys[i].clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(elem_local),
                        Rvalue::FieldAccess(subject_local, format!("_{}", i)),
                    ));
                    self.bind_match_pattern_vars(elem_local, &field_tys[i], p);
                }
            }
            _ => {}
        }
    }

    pub(super) fn build_compound_assign(
        &mut self,
        target: &Expr,
        op: pace_ast::BinaryOp,
        value: &Expr,
    ) -> Local {
        match target {
            Expr::Index {
                target: arr, index, ..
            } => {
                let arr_local = self.build_expr(arr);
                let arr_ty = self.locals[arr_local.0 as usize].clone();
                let idx_local = self.build_expr(index);
                match arr_ty {
                    Ty::List(elem_ty) => {
                        let cur = self.new_local((*elem_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cur),
                            Rvalue::ListGet(arr_local, idx_local),
                        ));
                        let rhs = self.build_expr(value);
                        let new_val = self.new_local((*elem_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(new_val),
                            Rvalue::BinaryOp(op, cur, rhs),
                        ));
                        let dummy = self.new_local(Ty::Void);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(dummy),
                            Rvalue::ListSet(arr_local, idx_local, new_val),
                        ));
                        new_val
                    }
                    Ty::Map(_, v_ty) => {
                        let cur = self.new_local((*v_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cur),
                            Rvalue::MapGet(arr_local, idx_local),
                        ));
                        let rhs = self.build_expr(value);
                        let new_val = self.new_local((*v_ty).clone());
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(new_val),
                            Rvalue::BinaryOp(op, cur, rhs),
                        ));
                        let dummy = self.new_local(Ty::Void);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(dummy),
                            Rvalue::MapSet(arr_local, idx_local, new_val),
                        ));
                        new_val
                    }
                    _ => self.build_expr(value),
                }
            }
            Expr::MemberAccess { object, member, .. } => {
                if let Expr::Ident(id, _, _, _) = &**object
                    && let Some(mangled) = self.resolved_global_names.get(id)
                    && self.named_types.values().any(|(tid, _)| tid == id)
                {
                    let static_name = format!("{}_{}", mangled, member);
                    let static_ty = self
                        .static_fields_env
                        .get(&static_name)
                        .cloned()
                        .unwrap_or(Ty::Int);
                    let cur = self.build_global_read(static_name.clone(), static_ty.clone());
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(static_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, cur, rhs),
                    ));
                    return self.emit_global_write(static_name, &static_ty, new_val);
                }
                let obj_local = self.build_expr(object);
                let obj_ty = self.locals[obj_local.0 as usize].clone();
                let mut field_ty = Ty::Int;
                if let Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) = obj_ty {
                    let defs = if matches!(obj_ty, Ty::Struct(_)) {
                        self.struct_defs.get(&id)
                    } else {
                        self.class_defs.get(&id)
                    };
                    if let Some(fields) = defs
                        && let Some(f) = fields.iter().find(|f| f.name == member.as_str())
                    {
                        field_ty = f.ty.clone();
                    }
                }
                let lval = Lvalue::FieldAccess(obj_local, member.to_string());
                let cur = self.new_local(field_ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(cur),
                    Rvalue::FieldAccess(obj_local, member.to_string()),
                ));
                let rhs = self.build_expr(value);
                let new_val = self.new_local(field_ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(new_val),
                    Rvalue::BinaryOp(op, cur, rhs),
                ));
                if Self::is_rc_ty(&field_ty) {
                    self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                    self.push_stmt(Statement::Release(lval.clone()));
                }
                self.push_stmt(Statement::Assign(lval, Rvalue::Use(new_val)));
                new_val
            }
            Expr::Ident(id, name, _, _) => {
                if let Some((cell_local, var_ty)) = self.boxed_var_cells.get(id).cloned() {
                    let cur = self.new_local(var_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cur),
                        Rvalue::BoxGet(cell_local, var_ty.clone()),
                    ));
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(var_ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, cur, rhs),
                    ));
                    if Self::is_rc_ty(&var_ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                    }
                    self.push_stmt(Statement::BoxSet(cell_local, new_val));
                    return new_val;
                }
                if let Some(&local) = self.hir_to_local.get(id) {
                    let ty = self.locals[local.0 as usize].clone();
                    let rhs = self.build_expr(value);
                    let new_val = self.new_local(ty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(new_val),
                        Rvalue::BinaryOp(op, local, rhs),
                    ));
                    if Self::is_rc_ty(&ty) {
                        self.push_stmt(Statement::Retain(Lvalue::Local(new_val)));
                        self.push_stmt(Statement::Release(Lvalue::Local(local)));
                    }
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(local),
                        Rvalue::Use(new_val),
                    ));
                    return new_val;
                }
                let ty = self
                    .global_env
                    .get(id)
                    .or_else(|| self.local_types.get(id))
                    .cloned()
                    .unwrap_or(Ty::Int);
                let g_name = self
                    .resolved_global_names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                let cur = self.build_global_read(g_name.clone(), ty.clone());
                let rhs = self.build_expr(value);
                let new_val = self.new_local(ty.clone());
                self.push_stmt(Statement::Assign(
                    Lvalue::Local(new_val),
                    Rvalue::BinaryOp(op, cur, rhs),
                ));
                self.emit_global_write(g_name, &ty, new_val)
            }
            _ => self.build_expr(value),
        }
    }
}
