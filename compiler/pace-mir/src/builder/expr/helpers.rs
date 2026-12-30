use super::super::MirBuilder;
use crate::mir::*;
use pace_ty::Ty;

impl<'a> MirBuilder<'a> {
    pub(crate) fn build_global_read(&mut self, global_name: String, ty: Ty) -> Local {
        let temp = self.new_local(ty);
        self.push_stmt(Statement::Assign(
            Lvalue::Local(temp),
            Rvalue::GlobalRead(global_name),
        ));
        self.retain_if_rc(temp);
        temp
    }

    pub(crate) fn emit_global_write(
        &mut self,
        global_name: String,
        target_ty: &Ty,
        rval_local: Local,
    ) -> Local {
        let store_local = if &self.locals[rval_local.0 as usize] != target_ty {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::Use(rval_local),
            ));
            self.retain_if_rc(coerced);
            coerced
        } else {
            rval_local
        };
        if self.is_owned_field_rc_ty(target_ty) {
            self.push_stmt(Statement::Retain(Lvalue::Local(store_local)));
        }
        self.push_stmt(Statement::GlobalWrite(global_name, store_local));
        store_local
    }

    pub(super) fn wrap_optional(ty: &Ty) -> Ty {
        if matches!(ty, Ty::Optional(_)) {
            ty.clone()
        } else {
            Ty::Optional(Box::new(ty.clone()))
        }
    }

    pub(in super::super) fn coerce_if_any(&mut self, local: Local, target_ty: &Ty) -> Local {
        if *target_ty == Ty::Any
            || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any)
            || matches!(target_ty, Ty::DynTrait(_))
            || matches!(target_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
        {
            self.coerce_to_ty(local, target_ty)
        } else {
            local
        }
    }

    pub(super) fn coerce_to_ty(&mut self, local: Local, target_ty: &Ty) -> Local {
        let src_ty = self.locals[local.0 as usize].clone();
        if &src_ty == target_ty {
            return local;
        }
        let target_is_any =
            *target_ty == Ty::Any || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any);
        let src_is_any =
            src_ty == Ty::Any || matches!(&src_ty, Ty::Optional(inner) if **inner == Ty::Any);
        let src_is_null = matches!(&src_ty, Ty::Optional(inner) if **inner == Ty::Void);

        if target_is_any && !src_is_any && !src_is_null {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::BoxAny(local),
            ));
            return coerced;
        }
        if src_ty == Ty::Any && !target_is_any {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::UnboxAny(local, target_ty.clone()),
            ));
            return coerced;
        }
        let target_dyn_id = match target_ty {
            Ty::DynTrait(id) => Some(*id),
            Ty::Optional(inner) if let Ty::DynTrait(id) = inner.as_ref() => Some(*id),
            _ => None,
        };
        if let Some(trait_id) = target_dyn_id
            && !matches!(src_ty, Ty::DynTrait(_))
            && !matches!(&src_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
            && !src_is_null
        {
            let coerced = self.new_local(target_ty.clone());
            self.push_stmt(Statement::Assign(
                Lvalue::Local(coerced),
                Rvalue::MakeDynTrait(local, src_ty, trait_id),
            ));
            return coerced;
        }
        let coerced = self.new_local(target_ty.clone());
        self.push_stmt(Statement::Assign(
            Lvalue::Local(coerced),
            Rvalue::Use(local),
        ));
        if !Self::is_fresh_boxed_optional(target_ty, &src_ty) {
            self.retain_if_rc(coerced);
        }
        coerced
    }

    pub(super) fn are_if_branch_types_compatible(target_ty: &Ty, src_ty: &Ty) -> bool {
        if target_ty == src_ty {
            return true;
        }
        if matches!(target_ty, Ty::Any)
            || matches!(target_ty, Ty::Optional(inner) if **inner == Ty::Any)
            || matches!(src_ty, Ty::Any)
            || matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Any)
        {
            return true;
        }
        if matches!(target_ty, Ty::DynTrait(_))
            || matches!(target_ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::DynTrait(_)))
        {
            return true;
        }
        if matches!(src_ty, Ty::Optional(inner) if **inner == Ty::Void)
            && matches!(target_ty, Ty::Optional(_))
        {
            return true;
        }
        if let Ty::Optional(inner) = target_ty
            && inner.as_ref() == src_ty
        {
            return true;
        }
        false
    }

    pub(super) fn unify_mir_literal_types(a: Ty, b: &Ty) -> Ty {
        if &a == b {
            return a;
        }
        if matches!(&a, Ty::Optional(inner) if **inner == Ty::Void)
            && !matches!(b, Ty::Optional(inner) if **inner == Ty::Void)
        {
            return match b {
                Ty::Optional(_) => b.clone(),
                other => Ty::Optional(Box::new(other.clone())),
            };
        }
        if matches!(b, Ty::Optional(inner) if **inner == Ty::Void) && !matches!(&a, Ty::Optional(_))
        {
            return Ty::Optional(Box::new(a));
        }
        if let Ty::Optional(inner) = &a
            && **inner == *b
        {
            return a;
        }
        if let Ty::Optional(inner) = b
            && **inner == a
        {
            return b.clone();
        }
        Ty::Any
    }

    pub(super) fn coerce_optional_args(&mut self, param_tys: &[Ty], arg_locals: &mut [Local]) {
        for (i, pty) in param_tys.iter().enumerate() {
            if i < arg_locals.len() && self.locals[arg_locals[i].0 as usize] != *pty {
                if *pty == Ty::Any || matches!(pty, Ty::Optional(inner) if **inner == Ty::Any) {
                    arg_locals[i] = self.coerce_to_ty(arg_locals[i], pty);
                } else if matches!(pty, Ty::Optional(_)) {
                    let coerced = self.new_local(pty.clone());
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(coerced),
                        Rvalue::Use(arg_locals[i]),
                    ));
                    self.retain_if_rc(coerced);
                    arg_locals[i] = coerced;
                }
            }
        }
    }

    pub(super) fn infer_closure_block_ret_ty(fn_builder: &MirBuilder) -> Ty {
        let mut inferred: Option<Ty> = None;
        for block in &fn_builder.blocks {
            if let Some(Terminator::Return(local)) = &block.terminator {
                let arm_ty = fn_builder.locals[local.0 as usize].clone();
                inferred = Some(match inferred {
                    None => arm_ty,
                    Some(prev) if prev == arm_ty => prev,
                    Some(Ty::Optional(inner)) if *inner == Ty::Void => match arm_ty {
                        Ty::Optional(_) => arm_ty,
                        other => Ty::Optional(Box::new(other)),
                    },
                    Some(prev) if matches!(&arm_ty, Ty::Optional(inner) if **inner == Ty::Void) => {
                        match prev {
                            Ty::Optional(_) => prev,
                            other => Ty::Optional(Box::new(other)),
                        }
                    }
                    Some(prev) => prev,
                });
            }
        }
        inferred.unwrap_or(Ty::Void)
    }
}
