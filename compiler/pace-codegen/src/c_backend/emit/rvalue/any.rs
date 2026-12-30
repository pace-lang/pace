use super::*;

impl CGenerator {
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

    pub(super) fn any_collection_type_id(ty: &Ty) -> u32 {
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

pub(in super::super) fn format_c_int_literal(raw: &str) -> String {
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

