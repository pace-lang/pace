use super::*;

#[test]
fn test_extern_fn_prototype_and_string_marshaling() {
    use pace_hir::HirId;
    use pace_mir::MirExternFunction;
    use pace_ty::ResolvedField;
    use std::collections::HashMap;

    let struct_id = HirId(1);
    let mut struct_defs = HashMap::new();
    struct_defs.insert(
        struct_id,
        vec![ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: false,
            is_private: false,
        }],
    );

    let main_body = MirBody {
        locals: vec![
            Ty::String,
            Ty::Struct(struct_id),
            Ty::Ptr(Box::new(Ty::Void)),
            Ty::String,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::String("hello".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(3)),
                    Rvalue::GlobalCall(
                        "main_custom_c_fn".to_string(),
                        vec![Local(0), Local(1), Local(2)],
                    ),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![MirExternFunction {
            c_name: "custom_c_fn".to_string(),
            mangled_name: "main_custom_c_fn".to_string(),
            params: vec![
                Ty::String,
                Ty::Struct(struct_id),
                Ty::Ptr(Box::new(Ty::Void)),
            ],
            return_type: Ty::String,
            header: None,
        }],
        link_libs: vec!["custom".to_string()],
        extern_consts: vec![],
        functions: vec![],
        main_body,
        struct_defs,
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: Default::default(),
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    assert!(code.contains("extern const char* custom_c_fn(const char*, struct pace_1, void*);"));
    assert!(
        code.contains(
            "pace_ffi_cstr_to_pace(custom_c_fn(pace_ffi_pace_to_cstr(_0), _1, (void*)_2))"
        )
    );
}

#[test]
fn test_nested_struct_and_enum_c_declaration_order() {
    use pace_mir::MirFunction;

    let outer_id = pace_hir::HirId(1);
    let inner_struct_id = pace_hir::HirId(2);
    let inner_enum_id = pace_hir::HirId(3);
    let leaf_id = pace_hir::HirId(4);

    let mut struct_defs = std::collections::HashMap::new();
    struct_defs.insert(
        outer_id,
        vec![
            pace_ty::ResolvedField {
                name: "inner".to_string(),
                ty: Ty::Struct(inner_struct_id),
                is_mut: true,
                is_private: false,
            },
            pace_ty::ResolvedField {
                name: "kind".to_string(),
                ty: Ty::Enum(inner_enum_id),
                is_mut: true,
                is_private: false,
            },
        ],
    );
    struct_defs.insert(
        inner_struct_id,
        vec![pace_ty::ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: true,
            is_private: false,
        }],
    );
    struct_defs.insert(
        leaf_id,
        vec![pace_ty::ResolvedField {
            name: "y".to_string(),
            ty: Ty::Int,
            is_mut: true,
            is_private: false,
        }],
    );

    let mut enum_defs = std::collections::HashMap::new();
    enum_defs.insert(
        inner_enum_id,
        vec![(
            "WithLeaf".to_string(),
            Some(vec![("leaf".to_string(), Ty::Struct(leaf_id))]),
        )],
    );

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![MirFunction {
            name: "closure_capture".to_string(),
            params: vec![],
            return_type: Ty::Void,
            is_async: false,
            is_actor_method: false,
            is_inline: false,
            body: MirBody {
                locals: vec![Ty::Void],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
            env_layout: Some(vec![(Local(0), Ty::Struct(outer_id))]),
        }],
        main_body: MirBody {
            locals: vec![Ty::Void],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
        struct_defs,
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs,
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    let leaf_pos = code.find("struct pace_4 {").expect("leaf struct");
    let inner_struct_pos = code.find("struct pace_2 {").expect("inner struct");
    let inner_enum_pos = code.find("struct pace_3 {").expect("inner enum");
    let outer_pos = code.find("struct pace_1 {").expect("outer struct");
    let env_pos = code
        .find("struct __Env_closure_capture {")
        .expect("env struct");

    assert!(leaf_pos < inner_enum_pos);
    assert!(inner_struct_pos < outer_pos);
    assert!(inner_enum_pos < outer_pos);
    assert!(outer_pos < env_pos);
}

#[test]
fn test_int_div_and_mod_use_guarded_helpers() {
    use pace_ast::BinaryOp;
    use pace_mir::Statement;

    let main_body = MirBody {
        locals: vec![
            Ty::Int,
            Ty::Int,
            Ty::Int,
            Ty::Int,
            Ty::Float,
            Ty::Float,
            Ty::Float,
            Ty::Float,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BinaryOp(BinaryOp::Div, Local(0), Local(1)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(3)),
                    Rvalue::BinaryOp(BinaryOp::Mod, Local(0), Local(1)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(6)),
                    Rvalue::BinaryOp(BinaryOp::Div, Local(4), Local(5)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(7)),
                    Rvalue::BinaryOp(BinaryOp::Mod, Local(4), Local(5)),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![],
        main_body,
        struct_defs: Default::default(),
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: Default::default(),
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    assert!(code.contains("pace_int_div(_0, _1)"));
    assert!(code.contains("pace_int_mod(_0, _1)"));
    assert!(code.contains("_4 / _5"));
    assert!(code.contains("fmod(_4, _5)"));
}

#[test]
fn test_ffi_c_abi_types_and_stdlib_symbols() {
    use pace_mir::MirExternFunction;

    let main_body = MirBody {
        locals: vec![
            Ty::Int,
            Ty::Bool,
            Ty::Int,
            Ty::String,
            Ty::Ptr(Box::new(Ty::Void)),
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::GlobalCall("main_my_ffi_check".to_string(), vec![Local(0), Local(1)]),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(4)),
                    Rvalue::GlobalCall("main_fopen".to_string(), vec![Local(3), Local(3)]),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![
            MirExternFunction {
                c_name: "my_ffi_check".to_string(),
                mangled_name: "main_my_ffi_check".to_string(),
                params: vec![Ty::Int, Ty::Bool],
                return_type: Ty::Bool,
                header: None,
            },
            MirExternFunction {
                c_name: "fopen".to_string(),
                mangled_name: "main_fopen".to_string(),
                params: vec![Ty::String, Ty::String],
                return_type: Ty::Ptr(Box::new(Ty::Void)),
                header: None,
            },
            MirExternFunction {
                c_name: "memcpy".to_string(),
                mangled_name: "main_memcpy".to_string(),
                params: vec![
                    Ty::Ptr(Box::new(Ty::Void)),
                    Ty::Ptr(Box::new(Ty::Void)),
                    Ty::Int,
                ],
                return_type: Ty::Ptr(Box::new(Ty::Void)),
                header: None,
            },
        ],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![],
        main_body,
        struct_defs: Default::default(),
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: Default::default(),
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    assert!(code.contains("#include <stdint.h>"));
    assert!(code.contains("#include <stdbool.h>"));
    assert!(code.contains("extern bool my_ffi_check(int64_t, bool);"));
    assert!(code.contains("my_ffi_check((int64_t)_0, (bool)(_1 != 0))"));
    assert!(!code.contains("extern void* fopen("));
    assert!(!code.contains("extern void* memcpy("));
    assert!(code.contains("(void*)fopen(pace_ffi_pace_to_cstr(_3), pace_ffi_pace_to_cstr(_3))"));
}

#[test]
fn test_ffi_callback_prototype_and_trampoline() {
    use pace_mir::{MirExternFunction, MirFunction};

    let cb_ty = Ty::Closure(vec![Ty::Int, Ty::Bool], Box::new(Ty::Int));
    let top_fn = MirFunction {
        name: "main_my_cb".to_string(),
        params: vec![Local(0), Local(1)],
        return_type: Ty::Int,
        is_async: false,
        is_actor_method: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Int, Ty::Bool],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };
    let closure_fn = MirFunction {
        name: "__closure_1".to_string(),
        params: vec![Local(0), Local(1)],
        return_type: Ty::Int,
        is_async: false,
        is_actor_method: false,
        is_inline: false,
        env_layout: Some(vec![]),
        body: MirBody {
            locals: vec![Ty::Int, Ty::Bool],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };
    let main_body = MirBody {
        locals: vec![
            Ty::Int,
            Ty::Function(vec![Ty::Int, Ty::Bool], Box::new(Ty::Int)),
            Ty::Int,
            Ty::Function(vec![Ty::Int, Ty::Bool], Box::new(Ty::Int)),
            Ty::Int,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::GlobalRead("main_my_cb".to_string()),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::GlobalCall("main_apply_cb".to_string(), vec![Local(0), Local(1)]),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(3)),
                    Rvalue::GlobalRead("__closure_1".to_string()),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(4)),
                    Rvalue::GlobalCall("main_apply_cb".to_string(), vec![Local(0), Local(3)]),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![MirExternFunction {
            c_name: "apply_cb".to_string(),
            mangled_name: "main_apply_cb".to_string(),
            params: vec![Ty::Int, cb_ty],
            return_type: Ty::Int,
            header: None,
        }],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![top_fn, closure_fn],
        main_body,
        struct_defs: Default::default(),
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: Default::default(),
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    assert!(code.contains("extern int64_t apply_cb(int64_t, int64_t (*)(int64_t, bool));"));
    assert!(code.contains("static int64_t __pace_ffi_cb_0(int64_t _p0, bool _p1)"));
    assert!(code.contains("main_my_cb((long long)_p0, (long long)_p1)"));
    assert!(code.contains("static int64_t __pace_ffi_cb_1(int64_t _p0, bool _p1)"));
    assert!(code.contains("__closure_1(NULL, (long long)_p0, (long long)_p1)"));
    assert!(code.contains("apply_cb((int64_t)_0, __pace_ffi_cb_0)"));
    assert!(code.contains("apply_cb((int64_t)_0, __pace_ffi_cb_1)"));
}

#[test]
fn test_deterministic_c_codegen_across_runs() {
    use pace_hir::HirId;
    use pace_ty::{ResolvedField, VTableEntry};
    use std::collections::HashMap;

    let mut struct_defs = HashMap::new();
    let mut enum_defs = HashMap::new();
    let mut class_defs = HashMap::new();
    let mut class_vtables = HashMap::new();

    for i in 1..=6u32 {
        struct_defs.insert(
            HirId(i),
            vec![ResolvedField {
                name: format!("f{}", i),
                ty: Ty::Int,
                is_mut: false,
                is_private: false,
            }],
        );
        enum_defs.insert(
            HirId(100 + i),
            vec![("V".to_string(), Some(vec![("x".to_string(), Ty::Int)]))],
        );
        class_defs.insert(
            HirId(200 + i),
            vec![ResolvedField {
                name: format!("c{}", i),
                ty: Ty::String,
                is_mut: false,
                is_private: false,
            }],
        );
        class_vtables.insert(
            HirId(200 + i),
            vec![VTableEntry {
                name: "m".to_string(),
                mangled_name: format!("fn_{}", i),
                ty: Ty::Function(vec![Ty::Class(HirId(200 + i))], Box::new(Ty::Void)),
            }],
        );
    }

    let make_program = || MirProgram {
        functions: vec![],
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        main_body: MirBody {
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
            locals: vec![Ty::Int],
        },
        struct_defs: struct_defs.clone(),
        class_defs: class_defs.clone(),
        class_vtables: class_vtables.clone(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: enum_defs.clone(),
        type_layouts: Default::default(),
        actor_defs: Default::default(),
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let first = CGenerator::new().generate(&make_program());
    for _ in 0..5 {
        let next = CGenerator::new().generate(&make_program());
        assert_eq!(first, next, "C codegen output must be deterministic");
    }
}
