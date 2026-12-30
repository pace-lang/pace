use crate::mir::*;
use pace_hir::HirCallArg;
use pace_ty::Ty;

use super::super::super::MirBuilder;

mod list;
mod map;
mod set;

impl<'a> MirBuilder<'a> {
    pub(super) fn build_collection_method_call(
        &mut self,
        obj_local: Local,
        obj_ty: &Ty,
        member: &str,
        args: &[HirCallArg],
    ) -> Option<Local> {
        match obj_ty {
            Ty::List(elem_ty) => self.build_list_method_call(obj_local, elem_ty, member, args),
            Ty::Map(k_ty, v_ty) => {
                self.build_map_method_call(obj_local, k_ty, v_ty, member, args)
            }
            Ty::Set(elem_ty) => self.build_set_method_call(obj_local, elem_ty, member, args),
            _ => None,
        }
    }
}
