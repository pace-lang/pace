#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    String,
    Bool,
    Struct(pace_hir::HirId),
    Class(pace_hir::HirId),
    Actor(pace_hir::HirId),
    Enum(pace_hir::HirId),
    DynTrait(pace_hir::HirId),
    Function(Vec<Ty>, Box<Ty>),
    Closure(Vec<Ty>, Box<Ty>),
    Optional(Box<Ty>),
    Weak(Box<Ty>),
    Future(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    List(Box<Ty>),
    Array(Box<Ty>, usize),
    Map(Box<Ty>, Box<Ty>),
    Set(Box<Ty>),
    StringBuilder,
    Bytes,
    CStr,
    Int8,
    Int16,
    Int32,
    Int64,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
    Float32,
    Ptr(Box<Ty>),
    Any,
    Void,
    Never,
}

impl Ty {
    pub fn is_int(&self) -> bool {
        matches!(
            self,
            Ty::Int
                | Ty::Int8
                | Ty::Int16
                | Ty::Int32
                | Ty::Int64
                | Ty::UInt8
                | Ty::UInt16
                | Ty::UInt32
                | Ty::UInt64
        )
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Float | Ty::Float32)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_int() || self.is_float()
    }
}
