use pace_ast::BinaryOp;
use pace_ty::Ty;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Local(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BasicBlockId(pub u32);

/// A sequential block of statements ending with a control-flow terminator.
#[derive(Debug, Clone, PartialEq)]
pub struct BasicBlock {
    pub statements: Vec<Statement>,
    pub terminator: Option<Terminator>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lvalue {
    Local(Local),
    FieldAccess(Local, String),
    EnumFieldAccess(Local, String, String), // Local, variant_name, field_name
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Assign(Lvalue, Rvalue),
    Retain(Lvalue),
    Release(Lvalue),
    GlobalWrite(String, Local),
    BoxSet(Local, Local),
    Line(pace_span::Span),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Int(String),
    Float(String),
    Bool(bool),
    String(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Rvalue {
    Use(Local),
    BinaryOp(BinaryOp, Local, Local),
    UnaryOp(pace_ast::UnaryOp, Local),
    Constant(Constant),
    Call(Local, Vec<Local>),
    BuiltinCall(String, Vec<Local>),
    GlobalCall(String, Vec<Local>),
    VirtualCall(usize, Local, Vec<Local>),
    GlobalRead(String),
    FieldAccess(Local, String),
    OptionalFieldAccess(Local, String),
    EnumFieldAccess(Local, String, String),
    Instantiate(pace_ty::Ty, Vec<Local>),
    StackInstantiate(pace_ty::Ty, Vec<Local>),
    InstantiateEnum(pace_hir::HirId, String, Vec<Local>),
    EnumTag(Local),
    MakeClosure(String, Vec<Local>),
    StackMakeClosure(String, Vec<Local>),
    ListNew(pace_ty::Ty, Local),
    SizeOf(pace_ty::Ty),
    AlignOf(pace_ty::Ty),
    ListGet(Local, Local),
    ListSet(Local, Local, Local),
    ArrayNew(pace_ty::Ty, usize, Vec<Local>),
    ArrayGet(Local, Local, usize),
    ArraySet(Local, Local, Local, usize),
    MapNew(pace_ty::Ty, pace_ty::Ty),
    MapNewWithCap(pace_ty::Ty, pace_ty::Ty, Local),
    MapGet(Local, Local),
    MapSet(Local, Local, Local),
    SetNew(pace_ty::Ty),
    ResultIsOk(Local),
    ResultOk(Local),
    ResultErr(Local),
    ResultPropagateErr(Local),
    BoxAny(Local),
    UnboxAny(Local, pace_ty::Ty),
    AnyIs(Local, pace_ty::Ty),
    AnyAsOpt(Local, pace_ty::Ty),
    MakeDynTrait(Local, pace_ty::Ty, pace_hir::HirId),
    DynCall(pace_hir::HirId, usize, Local, Vec<Local>),
    OptionIsSome(Local),
    BoxNew(Local),
    StackBoxNew(Local),
    BoxGet(Local, pace_ty::Ty),
    PtrAlloc(pace_ty::Ty, Local),
    PtrRead(Local, pace_ty::Ty),
    PtrWrite(Local, Local, pace_ty::Ty),
    PtrOffset(Local, Local, pace_ty::Ty),
    PtrCast(Local, pace_ty::Ty),
    PtrFree(Local),
    AddrOf(Local),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Terminator {
    Return(Local),
    Goto(BasicBlockId),
    Branch {
        cond: Local,
        then_block: BasicBlockId,
        else_block: BasicBlockId,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirBody {
    pub blocks: Vec<BasicBlock>,
    pub locals: Vec<pace_ty::Ty>,
}

/// A basic block-based function representation within MIR.
#[derive(Debug, Clone, PartialEq)]
pub struct MirFunction {
    pub name: String,
    pub params: Vec<Local>,
    pub return_type: Ty,
    pub is_async: bool,
    pub is_actor_method: bool,
    pub is_inline: bool,
    pub env_layout: Option<Vec<(Local, pace_ty::Ty)>>,
    pub body: MirBody,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirExternFunction {
    pub c_name: String,
    pub mangled_name: String,
    pub params: Vec<Ty>,
    pub return_type: Ty,
    pub header: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MirExternConst {
    pub c_name: String,
    pub mangled_name: String,
    pub ty: Ty,
    pub header: Option<String>,
}

/// Represents the entire Middle Intermediate Representation (MIR) of the program, optimized for control-flow analysis and lowering.
#[derive(Debug, Clone, PartialEq)]
pub struct MirProgram {
    pub functions: Vec<MirFunction>,
    pub extern_functions: Vec<MirExternFunction>,
    pub extern_consts: Vec<MirExternConst>,
    pub link_libs: Vec<String>,
    pub main_body: MirBody,
    pub struct_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    pub class_defs: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::ResolvedField>>,
    pub class_parents: std::collections::HashMap<pace_hir::HirId, pace_hir::HirId>,
    pub actor_defs: std::collections::HashSet<pace_hir::HirId>,
    pub class_vtables: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::VTableEntry>>,
    pub trait_vtables: std::collections::HashMap<pace_hir::HirId, Vec<pace_ty::Ty>>,
    pub trait_impls: Vec<(pace_ty::Ty, pace_hir::HirId, Vec<String>)>,
    #[allow(clippy::type_complexity)]
    pub enum_defs: std::collections::HashMap<
        pace_hir::HirId,
        Vec<(String, Option<Vec<(String, pace_ty::Ty)>>)>,
    >,
    pub type_layouts: std::collections::HashMap<pace_hir::HirId, pace_ty::TypeLayout>,
    pub global_vars: Vec<(String, pace_ty::Ty)>,
    pub function_modules: std::collections::HashMap<String, String>,
    pub function_spans: std::collections::HashMap<String, pace_span::Span>,
    pub thread_local_locals: std::collections::HashMap<String, std::collections::HashSet<Local>>,
}
