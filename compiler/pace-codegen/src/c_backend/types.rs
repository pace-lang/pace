use pace_ty::Ty;

use super::CGenerator;

impl CGenerator {
    pub(super) fn is_boxed_collection_ty(ty: &Ty) -> bool {
        matches!(ty, Ty::Struct(_) | Ty::Enum(_) | Ty::Result(_, _))
    }

    pub(super) fn is_opt_int_or_float(ty: &Ty) -> bool {
        matches!(ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Int | Ty::Float))
    }

    pub(super) fn is_opt_bool(ty: &Ty) -> bool {
        matches!(ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Bool))
    }

    pub(super) fn is_opt_struct(ty: &Ty) -> Option<pace_hir::HirId> {
        if let Ty::Optional(inner) = ty
            && let Ty::Struct(id) = inner.as_ref()
        {
            Some(*id)
        } else {
            None
        }
    }

    pub(super) fn is_opt_enum(ty: &Ty) -> Option<pace_hir::HirId> {
        if let Ty::Optional(inner) = ty
            && let Ty::Enum(id) = inner.as_ref()
        {
            Some(*id)
        } else {
            None
        }
    }

    pub(super) fn is_opt_result(ty: &Ty) -> bool {
        matches!(ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Result(_, _)))
    }

    pub(super) fn is_unboxed_value_opt(ty: &Ty) -> bool {
        matches!(ty, Ty::Optional(inner) if Self::is_boxed_collection_ty(inner))
    }

    pub(super) fn is_freshly_boxed_in_collection(ty: &Ty) -> bool {
        Self::is_boxed_collection_ty(ty) || Self::is_unboxed_value_opt(ty)
    }

    pub(super) fn emit_opt_raw_val_ptr(local: pace_mir::Local, ty: &Ty) -> String {
        if matches!(ty, Ty::Optional(inner) if matches!(inner.as_ref(), Ty::Float)) {
            format!("pace_float_to_ptr(_{}.value)", local.0)
        } else {
            format!("(void*)(intptr_t)_{}.value", local.0)
        }
    }

    pub(super) fn emit_box_for_collection(&self, local: pace_mir::Local, ty: &Ty) -> String {
        if Self::is_opt_bool(ty) {
            return format!("pace_opt_bool_to_ptr(_{})", local.0);
        }
        if let Some(opt_name) = Self::is_primitive_opt(ty) {
            if opt_name == "PaceOptFloat" {
                return format!(
                    "(_{}.has_value ? memcpy(pace_alloc(sizeof(double), NULL), &_{}.value, sizeof(double)) : NULL)",
                    local.0, local.0
                );
            }
            return format!(
                "(_{}.has_value ? memcpy(pace_alloc(sizeof(long long), NULL), &_{}.value, sizeof(long long)) : NULL)",
                local.0, local.0
            );
        }
        if let Ty::Optional(inner) = ty {
            match inner.as_ref() {
                Ty::Struct(id) => {
                    return format!(
                        "(_{}.has_value ? pace_struct_{}_box_alloc(_{}.value) : NULL)",
                        local.0, id.0, local.0
                    );
                }
                Ty::Enum(id) => {
                    return format!(
                        "(_{}.tag != -1 ? pace_enum_{}_box_alloc(_{}) : NULL)",
                        local.0, id.0, local.0
                    );
                }
                Ty::Result(ok_ty, err_ty) => {
                    let retain_ok = i32::from(Self::is_result_payload_arc_ptr(ok_ty));
                    let retain_err = i32::from(Self::is_result_payload_arc_ptr(err_ty));
                    return format!(
                        "(_{}.is_ok != -1 ? pace_result_box_alloc(_{}, {}, {}) : NULL)",
                        local.0, local.0, retain_ok, retain_err
                    );
                }
                _ => {}
            }
        }
        let c_ty = self.emit_c_type(ty);
        if c_ty.contains('*') {
            format!("(void*)_{}", local.0)
        } else if matches!(ty, Ty::Float) {
            format!("pace_float_to_ptr(_{})", local.0)
        } else if let Ty::Struct(id) = ty {
            format!("pace_struct_{}_box_alloc(_{})", id.0, local.0)
        } else if let Ty::Enum(id) = ty {
            format!("pace_enum_{}_box_alloc(_{})", id.0, local.0)
        } else if let Ty::Result(ok_ty, err_ty) = ty {
            let retain_ok = i32::from(Self::is_result_payload_arc_ptr(ok_ty));
            let retain_err = i32::from(Self::is_result_payload_arc_ptr(err_ty));
            format!(
                "pace_result_box_alloc(_{}, {}, {})",
                local.0, retain_ok, retain_err
            )
        } else if Self::is_boxed_collection_ty(ty) {
            format!(
                "memcpy(pace_alloc(sizeof({}), NULL), &_{}, sizeof({}))",
                c_ty, local.0, c_ty
            )
        } else {
            format!("(void*)(intptr_t)_{}", local.0)
        }
    }

    pub(super) fn array_c_struct_name(elem: &Ty, len: usize) -> String {
        fn elem_sig(ty: &Ty) -> String {
            match ty {
                Ty::Int => "i64".to_string(),
                Ty::Float => "f64".to_string(),
                Ty::Float32 => "f32".to_string(),
                Ty::Bool => "bool".to_string(),
                Ty::Int8 => "i8".to_string(),
                Ty::Int16 => "i16".to_string(),
                Ty::Int32 => "i32".to_string(),
                Ty::Int64 => "i64w".to_string(),
                Ty::UInt8 => "u8".to_string(),
                Ty::UInt16 => "u16".to_string(),
                Ty::UInt32 => "u32".to_string(),
                Ty::UInt64 => "u64".to_string(),
                Ty::String => "str".to_string(),
                Ty::Bytes => "bytes".to_string(),
                Ty::CStr => "cstr".to_string(),
                Ty::Struct(id) => format!("s{}", id.0),
                Ty::Class(id) => format!("c{}", id.0),
                Ty::Enum(id) => format!("e{}", id.0),
                Ty::Actor(id) => format!("a{}", id.0),
                Ty::Ptr(_) => "ptr".to_string(),
                Ty::Array(inner, n) => format!("arr_{}_{}", elem_sig(inner), n),
                _ => "val".to_string(),
            }
        }
        format!("PaceArr_{}_{}", elem_sig(elem), len)
    }

    pub(super) fn is_primitive_opt(ty: &Ty) -> Option<&'static str> {
        if let Ty::Optional(inner) = ty {
            match inner.as_ref() {
                Ty::Int => Some("PaceOptInt"),
                Ty::Float => Some("PaceOptFloat"),
                Ty::Bool => Some("PaceOptBool"),
                _ => None,
            }
        } else {
            None
        }
    }

    pub(super) fn is_refcounted_ptr(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::Class(_)
                | Ty::Actor(_)
                | Ty::DynTrait(_)
                | Ty::String
                | Ty::List(_)
                | Ty::Map(_, _)
                | Ty::Set(_)
                | Ty::StringBuilder
                | Ty::Bytes
                | Ty::Any
                | Ty::Closure(_, _)
                | Ty::Function(_, _)
                | Ty::Future(_)
        )
    }

    pub(super) fn is_class_deinit_release_ty(ty: &Ty) -> bool {
        match ty {
            Ty::Class(_)
            | Ty::Actor(_)
            | Ty::DynTrait(_)
            | Ty::String
            | Ty::List(_)
            | Ty::Map(_, _)
            | Ty::Set(_)
            | Ty::StringBuilder
            | Ty::Bytes
            | Ty::Any
            | Ty::Closure(_, _)
            | Ty::Future(_)
            | Ty::Weak(_) => true,
            Ty::Optional(inner) => matches!(
                inner.as_ref(),
                Ty::Class(_)
                    | Ty::Actor(_)
                    | Ty::DynTrait(_)
                    | Ty::String
                    | Ty::List(_)
                    | Ty::Map(_, _)
                    | Ty::Set(_)
                    | Ty::StringBuilder
                    | Ty::Bytes
                    | Ty::Any
                    | Ty::Closure(_, _)
                    | Ty::Future(_)
                    | Ty::Weak(_)
            ),
            _ => false,
        }
    }

    pub(super) fn release_fn_for_ty(ty: &Ty) -> &'static str {
        if matches!(ty, Ty::Weak(_)) {
            "pace_weak_release"
        } else {
            "pace_release"
        }
    }

    pub(super) fn is_result_payload_arc_ptr(ty: &Ty) -> bool {
        Self::is_class_deinit_release_ty(ty)
            || Self::is_boxed_collection_ty(ty)
            || Self::is_unboxed_value_opt(ty)
            || Self::is_primitive_opt(ty).is_some()
            || matches!(ty, Ty::Float)
    }

    pub(super) fn is_closure_env_release_ty(ty: &Ty) -> bool {
        Self::is_class_deinit_release_ty(ty)
            || matches!(ty, Ty::Optional(inner) if **inner == Ty::Void)
    }

    pub(super) fn emit_box_for_result(&self, local: pace_mir::Local, ty: &Ty) -> String {
        let is_rc = match ty {
            Ty::Optional(inner) => Self::is_refcounted_ptr(inner),
            _ => Self::is_refcounted_ptr(ty),
        };
        if is_rc {
            format!("pace_retain_ptr((void*)_{})", local.0)
        } else {
            self.emit_box_for_ptr(local, ty)
        }
    }

    pub(super) fn emit_box_for_ptr(&self, local: pace_mir::Local, ty: &Ty) -> String {
        if let Ty::Optional(inner) = ty {
            match inner.as_ref() {
                Ty::Struct(id) => {
                    return format!(
                        "(_{}.has_value ? pace_struct_{}_box_alloc(_{}.value) : NULL)",
                        local.0, id.0, local.0
                    );
                }
                Ty::Enum(id) => {
                    return format!(
                        "(_{}.tag != -1 ? pace_enum_{}_box_alloc(_{}) : NULL)",
                        local.0, id.0, local.0
                    );
                }
                Ty::Result(ok_ty, err_ty) => {
                    let retain_ok = i32::from(Self::is_result_payload_arc_ptr(ok_ty));
                    let retain_err = i32::from(Self::is_result_payload_arc_ptr(err_ty));
                    return format!(
                        "(_{}.is_ok != -1 ? pace_result_box_alloc(_{}, {}, {}) : NULL)",
                        local.0, local.0, retain_ok, retain_err
                    );
                }
                _ => {}
            }
        }
        let c_ty = self.emit_c_type(ty);
        if c_ty == "void" {
            "NULL".to_string()
        } else if c_ty.contains('*') {
            format!("(void*)_{}", local.0)
        } else if let Ty::Struct(id) = ty {
            format!("pace_struct_{}_box_alloc(_{})", id.0, local.0)
        } else if let Ty::Enum(id) = ty {
            format!("pace_enum_{}_box_alloc(_{})", id.0, local.0)
        } else if let Ty::Result(ok_ty, err_ty) = ty {
            let retain_ok = i32::from(Self::is_result_payload_arc_ptr(ok_ty));
            let retain_err = i32::from(Self::is_result_payload_arc_ptr(err_ty));
            format!(
                "pace_result_box_alloc(_{}, {}, {})",
                local.0, retain_ok, retain_err
            )
        } else if Self::is_boxed_collection_ty(ty)
            || Self::is_primitive_opt(ty).is_some()
            || matches!(ty, Ty::Float)
        {
            format!(
                "memcpy(pace_alloc(sizeof({}), NULL), &_{}, sizeof({}))",
                c_ty, local.0, c_ty
            )
        } else {
            format!("(void*)(intptr_t)_{}", local.0)
        }
    }

    pub(super) fn emit_c_type(&self, ty: &Ty) -> String {
        if let Some(opt_name) = Self::is_primitive_opt(ty) {
            return opt_name.to_string();
        }
        if let Ty::Optional(inner) = ty {
            match inner.as_ref() {
                Ty::Struct(id) => return format!("PaceOpt_struct_{}", id.0),
                Ty::Enum(id) => return format!("struct pace_{}", id.0),
                Ty::Result(_, _) => return "PaceResult".to_string(),
                _ => {}
            }
        }
        match ty {
            Ty::Int | Ty::Bool => "long long".to_string(),
            Ty::Float => "double".to_string(),
            Ty::String => "struct PaceString*".to_string(),
            Ty::Struct(id) => format!("struct pace_{}", id.0),
            Ty::Class(id) | Ty::Actor(id) => format!("struct pace_{}*", id.0),
            Ty::DynTrait(id) => format!("struct pace_dyn_{}*", id.0),
            Ty::Enum(id) => format!("struct pace_{}", id.0),
            Ty::Closure(_, _) => "PaceClosure*".to_string(),
            Ty::Function(_, _) => "void*".to_string(),
            Ty::Optional(inner) => {
                let inner_c = self.emit_c_type(inner);
                if inner_c == "void" {
                    "void*".to_string()
                } else {
                    inner_c
                }
            }
            Ty::Future(_) => "void*".to_string(),
            Ty::Weak(inner) => self.emit_c_type(inner),
            Ty::Ptr(inner) => {
                if **inner == Ty::Void {
                    "void*".to_string()
                } else {
                    format!("{}*", self.emit_c_type(inner))
                }
            }
            Ty::Result(_, _) => "PaceResult".to_string(),
            Ty::List(_) => "struct PaceList*".to_string(),
            Ty::Array(elem, len) => format!("struct {}", Self::array_c_struct_name(elem, *len)),
            Ty::Map(_, _) => "struct PaceMap*".to_string(),
            Ty::Set(_) => "struct PaceSet*".to_string(),
            Ty::StringBuilder => "struct PaceStringBuilder*".to_string(),
            Ty::Bytes => "struct PaceBytes*".to_string(),
            Ty::CStr => "const char*".to_string(),
            Ty::Int8 => "int8_t".to_string(),
            Ty::Int16 => "int16_t".to_string(),
            Ty::Int32 => "int32_t".to_string(),
            Ty::Int64 => "int64_t".to_string(),
            Ty::UInt8 => "uint8_t".to_string(),
            Ty::UInt16 => "uint16_t".to_string(),
            Ty::UInt32 => "uint32_t".to_string(),
            Ty::UInt64 => "uint64_t".to_string(),
            Ty::Float32 => "float".to_string(),
            Ty::Any => "struct PaceAny*".to_string(),
            Ty::Void | Ty::Never => "void".to_string(),
        }
    }

    pub(super) fn emit_c_default_val(&self, ty: &Ty) -> String {
        if Self::is_primitive_opt(ty).is_some() {
            return "{0, 0}".to_string();
        }
        if let Ty::Optional(inner) = ty {
            match inner.as_ref() {
                Ty::Struct(_) => return "{0, {0}}".to_string(),
                Ty::Enum(_) => return "{-1}".to_string(),
                Ty::Result(_, _) => return "{-1, NULL, NULL}".to_string(),
                _ => {}
            }
        }
        match ty {
            Ty::Int
            | Ty::Bool
            | Ty::Float
            | Ty::Float32
            | Ty::Int8
            | Ty::Int16
            | Ty::Int32
            | Ty::Int64
            | Ty::UInt8
            | Ty::UInt16
            | Ty::UInt32
            | Ty::UInt64 => "0".to_string(),
            Ty::String
            | Ty::CStr
            | Ty::Class(_)
            | Ty::Actor(_)
            | Ty::DynTrait(_)
            | Ty::Function(_, _)
            | Ty::Closure(_, _)
            | Ty::List(_)
            | Ty::Map(_, _)
            | Ty::Set(_)
            | Ty::StringBuilder
            | Ty::Bytes
            | Ty::Any
            | Ty::Weak(_) => "NULL".to_string(),
            Ty::Struct(_) | Ty::Enum(_) | Ty::Array(_, _) => "{0}".to_string(),
            Ty::Optional(inner) => {
                let default_val = self.emit_c_default_val(inner);
                if default_val.is_empty() {
                    "NULL".to_string()
                } else {
                    default_val
                }
            }
            Ty::Future(_) | Ty::Ptr(_) => "NULL".to_string(),
            Ty::Result(_, _) => "{0, NULL, NULL}".to_string(),
            Ty::Void | Ty::Never => "".to_string(),
        }
    }
}
