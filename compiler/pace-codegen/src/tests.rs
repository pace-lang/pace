use super::*;
use pace_mir::{
    BasicBlock, Constant, Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator,
};
use pace_ty::Ty;

#[test]
fn test_c_generation() {
    // Construct a mock MirBody for `_0 = 42; _1 = "hello"; retain(_1); return _0;`
    let body = MirBody {
        locals: vec![Ty::Int, Ty::String],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Int("42".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::String("hello".to_string())),
                ),
                Statement::Retain(Lvalue::Local(Local(1))),
            ],
            terminator: Some(Terminator::Return(Local(0))),
        }],
    };

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![],
        main_body: body,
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

    assert!(code.contains("long long _0 = 0;"));
    assert!(code.contains("struct PaceString* _1 = NULL;"));
    assert!(code.contains("_0 = 42;"));
    assert!(code.contains("static PaceStaticString __pace_str_lit_0"));
    assert!(code.contains("\"hello\""));
    assert!(code.contains("_1 = (&__pace_str_lit_0.str);"));
    assert!(code.contains("pace_retain_local(_1);"));
}

#[test]
fn test_class_deinit_releases_rc_fields_and_runs_user_deinit() {
    use pace_hir::HirId;
    use pace_mir::MirFunction;
    use pace_ty::{ResolvedField, VTableEntry};
    use std::collections::HashMap;

    let class_id = HirId(10);
    let mut class_defs = HashMap::new();
    class_defs.insert(
        class_id,
        vec![
            ResolvedField {
                name: "count".to_string(),
                ty: Ty::Int,
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "name".to_string(),
                ty: Ty::String,
                is_mut: true,
                is_private: false,
            },
            ResolvedField {
                name: "items".to_string(),
                ty: Ty::List(Box::new(Ty::Int)),
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "scores".to_string(),
                ty: Ty::Map(Box::new(Ty::String), Box::new(Ty::Int)),
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "tags".to_string(),
                ty: Ty::Set(Box::new(Ty::String)),
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "sb".to_string(),
                ty: Ty::StringBuilder,
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "child".to_string(),
                ty: Ty::Optional(Box::new(Ty::Class(class_id))),
                is_mut: true,
                is_private: false,
            },
            ResolvedField {
                name: "opt_int".to_string(),
                ty: Ty::Optional(Box::new(Ty::Int)),
                is_mut: false,
                is_private: false,
            },
        ],
    );

    let mut class_vtables = HashMap::new();
    class_vtables.insert(
        class_id,
        vec![VTableEntry {
            name: "deinit".to_string(),
            ty: Ty::Function(vec![Ty::Class(class_id)], Box::new(Ty::Void)),
            mangled_name: "Box_deinit".to_string(),
        }],
    );

    let deinit_fn = MirFunction {
        name: "Box_deinit".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Void,
        is_async: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Class(class_id)],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: None,
            }],
        },
    };

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![deinit_fn],
        main_body: MirBody {
            locals: vec![],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: None,
            }],
        },
        struct_defs: Default::default(),
        class_defs,
        class_vtables,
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

    let fwd_idx = code
        .find("void Box_deinit(struct pace_10* _0);")
        .expect("forward decl for Box_deinit");
    let deinit_idx = code
        .find("void pace_10_deinit(void* ptr)")
        .expect("pace_10_deinit definition");
    assert!(
        fwd_idx < deinit_idx,
        "Box_deinit must be forward-declared before pace_10_deinit"
    );

    let user_call_idx = code
        .find("Box_deinit((void*)self);")
        .expect("user deinit call");
    let rel_name_idx = code
        .find("pace_release(self->name);")
        .expect("release string field");
    assert!(
        user_call_idx < rel_name_idx,
        "user deinit must run before releasing fields"
    );

    assert!(code.contains("pace_release(self->items);"));
    assert!(code.contains("pace_release(self->scores);"));
    assert!(code.contains("pace_release(self->tags);"));
    assert!(code.contains("pace_release(self->sb);"));
    assert!(code.contains("pace_release(self->child);"));
    assert!(!code.contains("pace_release(self->count);"));
    assert!(!code.contains("pace_release(self->opt_int);"));
}

#[test]
fn test_closure_deinit_and_boxed_opt_int_sizing() {
    use pace_mir::{MirFunction, Statement};

    let closure_fn = MirFunction {
        name: "__closure_test_1".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Optional(Box::new(Ty::Int)),
        is_async: false,
        is_inline: false,
        env_layout: Some(vec![
            (Local(1), Ty::List(Box::new(Ty::Int))),
            (Local(2), Ty::Optional(Box::new(Ty::Void))),
            (Local(3), Ty::Int),
        ]),
        body: MirBody {
            locals: vec![
                Ty::Bool,
                Ty::List(Box::new(Ty::Int)),
                Ty::Optional(Box::new(Ty::Void)),
                Ty::Int,
            ],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(2))),
            }],
        },
    };

    let main_body = MirBody {
        locals: vec![
            Ty::List(Box::new(Ty::Int)),
            Ty::Optional(Box::new(Ty::Void)),
            Ty::Optional(Box::new(Ty::Int)),
            Ty::Optional(Box::new(Ty::Void)),
            Ty::Closure(vec![Ty::Bool], Box::new(Ty::Optional(Box::new(Ty::Int)))),
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(Lvalue::Local(Local(1)), Rvalue::BoxNew(Local(0))),
                Statement::BoxSet(Local(1), Local(0)),
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::BoxNew(Local(2))),
                Statement::Assign(
                    Lvalue::Local(Local(4)),
                    Rvalue::MakeClosure("__closure_test_1".to_string(), vec![Local(0), Local(1)]),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![closure_fn],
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

    assert!(code.contains("static inline void pace_closure_deinit(void* ptr)"));
    assert!(code.contains("static inline void pace_box_rc_deinit(void* ptr)"));
    assert!(code.contains("static inline void __Env___closure_test_1_deinit(void* ptr)"));
    assert!(code.contains("pace_release(env->_1);"));
    assert!(code.contains("pace_release(env->_2);"));
    assert!(!code.contains("pace_release(env->_3);"));

    // MakeClosure registers both closure and env destructors
    assert!(code.contains("pace_alloc(sizeof(PaceClosure), pace_closure_deinit)"));
    assert!(code.contains(
        "pace_alloc(sizeof(struct __Env___closure_test_1), __Env___closure_test_1_deinit)"
    ));

    // BoxNew uses PaceOptInt size for PaceOptInt, and pace_box_rc_deinit for List*
    assert!(code.contains("pace_alloc(sizeof(PaceOptInt), NULL)"));
    assert!(code.contains("pace_alloc(sizeof(struct PaceList*), pace_box_rc_deinit)"));
    // BoxSet on RC pointer box releases old value before overwrite
    assert!(code.contains("pace_release(*(void**)_1);"));
}

#[test]
fn test_global_write_releases_previous_rc_value() {
    use pace_hir::HirId;
    use pace_mir::Statement;

    let main_body = MirBody {
        locals: vec![Ty::Class(HirId(10)), Ty::Int],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::GlobalWrite("g_cfg".to_string(), Local(0)),
                Statement::GlobalWrite("g_count".to_string(), Local(1)),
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
        global_vars: vec![
            ("g_cfg".to_string(), Ty::Class(HirId(10))),
            ("g_count".to_string(), Ty::Int),
        ],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    let rel_idx = code
        .find("pace_release(g_cfg);")
        .expect("release previous g_cfg");
    let assign_idx = code.find("g_cfg = _0;").expect("assign g_cfg");
    assert!(rel_idx < assign_idx);
    assert!(!code.contains("pace_release(g_count);"));
}

#[test]
fn test_collection_take_boxing_and_opt_zero_helpers() {
    use pace_mir::Statement;

    let main_body = MirBody {
        locals: vec![
            Ty::List(Box::new(Ty::Optional(Box::new(Ty::Int)))),
            Ty::Int,
            Ty::Optional(Box::new(Ty::Int)),
            Ty::Void,
            Ty::Float,
            Ty::Map(Box::new(Ty::String), Box::new(Ty::Float)),
            Ty::String,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::ListNew(Ty::Optional(Box::new(Ty::Int)), Local(1)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(3)),
                    Rvalue::BuiltinCall("pace_list_push".to_string(), vec![Local(0), Local(2)]),
                ),
                Statement::Assign(Lvalue::Local(Local(2)), Rvalue::ListGet(Local(0), Local(1))),
                Statement::Assign(
                    Lvalue::Local(Local(5)),
                    Rvalue::MapNew(Ty::String, Ty::Float),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(3)),
                    Rvalue::MapSet(Local(5), Local(6), Local(4)),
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

    assert!(code.contains("pace_list_new(_1, NULL)"));
    assert!(code.contains("pace_list_push_opt(_0, _2.has_value, (void*)(intptr_t)_2.value)"));
    assert!(code.contains("pace_list_get_opt(_0, _1, &__has)"));
    assert!(code.contains("pace_map_new(0, 1, NULL)"));
    assert!(code.contains("pace_map_set_str(_5, _6, pace_float_to_ptr(_4))"));
}

#[test]
fn test_float_map_key_codegen() {
    use pace_mir::Statement;

    let main_body = MirBody {
        locals: vec![
            Ty::Map(Box::new(Ty::Float), Box::new(Ty::Float)),
            Ty::Float,
            Ty::Float,
            Ty::Optional(Box::new(Ty::Float)),
            Ty::Void,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::MapNew(Ty::Float, Ty::Float),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(4)),
                    Rvalue::MapSet(Local(0), Local(1), Local(2)),
                ),
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::MapGet(Local(0), Local(1))),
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

    assert!(code.contains("pace_map_new(0, 2, NULL)"));
    assert!(code.contains("pace_map_set_float(_0, _1, pace_float_to_ptr(_2))"));
    assert!(code.contains("pace_map_get_float(_0, _1, &__found)"));
    assert!(code.contains("pace_opt_float_from_found(__p, __found)"));
}

#[test]
fn test_async_fn_float_and_struct_return_boxing() {
    use pace_hir::HirId;
    use pace_mir::MirFunction;
    use pace_ty::ResolvedField;

    let mut struct_defs = std::collections::HashMap::new();
    struct_defs.insert(
        HirId(0),
        vec![ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: false,
            is_private: false,
        }],
    );

    let async_float_fn = MirFunction {
        name: "async_float".to_string(),
        params: vec![],
        return_type: Ty::Float,
        is_async: true,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Float],
            blocks: vec![BasicBlock {
                statements: vec![Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Float("3.5".to_string())),
                )],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };

    let async_struct_fn = MirFunction {
        name: "async_struct".to_string(),
        params: vec![],
        return_type: Ty::Struct(HirId(0)),
        is_async: true,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Struct(HirId(0))],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };

    let main_body = MirBody {
        locals: vec![
            Ty::Void,             // _0 fiber ptr
            Ty::Float,            // _1 awaited float
            Ty::Struct(HirId(0)), // _2 awaited struct
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::BuiltinCall("pace_await_fiber".to_string(), vec![Local(0)]),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BuiltinCall("pace_await_fiber".to_string(), vec![Local(0)]),
                ),
            ],
            terminator: None,
        }],
    };

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![async_float_fn, async_struct_fn],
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

    assert!(code.contains("void* async_float(void);"));
    assert!(code.contains("void* async_struct(void);"));
    assert!(code.contains("pace_fiber_set_current_result_arc(memcpy(pace_alloc(sizeof(double), NULL), &_0, sizeof(double)), 1);"));
    assert!(code.contains("pace_fiber_set_current_result_arc(pace_struct_0_box_alloc(_0), 1);"));
    assert!(code.contains("_1 = *(double*)__aw;\n    pace_release(__aw); }"));
    assert!(code.contains("_2 = *(struct pace_0*)__aw;\n    pace_release(__aw); }"));
}

#[test]
fn test_direct_heap_object_initialization_without_memcpy() {
    use pace_hir::HirId;
    use pace_ty::ResolvedField;
    use std::collections::HashMap;

    let class_id = HirId(42);
    let mut class_defs = HashMap::new();
    class_defs.insert(
        class_id,
        vec![
            ResolvedField {
                name: "x".to_string(),
                ty: Ty::Int,
                is_mut: false,
                is_private: false,
            },
            ResolvedField {
                name: "y".to_string(),
                ty: Ty::Int,
                is_mut: false,
                is_private: false,
            },
        ],
    );
    let mut class_vtables = HashMap::new();
    class_vtables.insert(class_id, vec![]);

    let main_body = MirBody {
        locals: vec![Ty::Int, Ty::Int, Ty::Class(class_id)],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Int("10".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::Int("20".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::Instantiate(Ty::Class(class_id), vec![Local(0), Local(1)]),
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
        class_defs,
        class_vtables,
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

    assert!(code.contains("struct pace_42* __obj = (struct pace_42*)pace_alloc(sizeof(struct pace_42), pace_42_deinit);"));
    assert!(!code.contains("__obj->vtable = &pace_42_vtable_inst;"));
    assert!(code.contains("__obj->x = _0;"));
    assert!(code.contains("__obj->y = _1;"));
    assert!(!code.contains("memcpy(pace_alloc(sizeof(struct pace_42)"));
}

#[test]
fn test_list_pop_and_remove_at_release_boxed_elements() {
    let main_body = MirBody {
        locals: vec![
            Ty::List(Box::new(Ty::Float)),
            Ty::Optional(Box::new(Ty::Float)),
            Ty::Float,
            Ty::Int,
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::BuiltinCall("pace_list_pop".to_string(), vec![Local(0)]),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BuiltinCall(
                        "pace_list_remove_at".to_string(),
                        vec![Local(0), Local(3)],
                    ),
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

    assert!(code.contains("pace_list_len(_0) > 0"));
    assert!(code.contains("pace_opt_float_from_found(__p, __has)"));
    assert!(code.contains("pace_ptr_to_float(pace_list_remove_at((void*)_0, _3))"));
}

#[test]
fn test_print_vs_println_codegen() {
    use pace_mir::Statement;

    let main_body = MirBody {
        locals: vec![Ty::Int, Ty::String, Ty::Int],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Int("7".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::String("hi".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BuiltinCall("print".to_string(), vec![Local(0)]),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BuiltinCall("println".to_string(), vec![Local(1)]),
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

    assert!(code.contains("pace_print_int_raw(_0)"));
    assert!(code.contains("pace_print_string((void*)_1)"));
}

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

#[test]
fn test_multi_tu_codegen_and_line_directives() {
    let mut sm = pace_span::SourceMap::new();
    let f_main = sm.add_file(
        "src/main.pace".to_string(),
        "fn helper() -> int\nfn main() -> int {\n    return 42\n}\n".to_string(),
    );
    let f_util = sm.add_file(
        "src/util.pace".to_string(),
        "// comment\nfn util_add(a: int) -> int {\n    return a\n}\n".to_string(),
    );

    let main_stmt_span = pace_span::Span::new(f_main, 38, 47); // line 3
    let util_stmt_span = pace_span::Span::new(f_util, 42, 50); // line 3

    let main_fn = pace_mir::MirFunction {
        name: "main".to_string(),
        params: vec![],
        return_type: Ty::Int,
        is_async: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Line(main_stmt_span),
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Constant(Constant::Int("42".to_string())),
                    ),
                ],
                terminator: Some(Terminator::Return(Local(0))),
            }],
            locals: vec![Ty::Int],
        },
    };

    let util_fn = pace_mir::MirFunction {
        name: "util_add".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Int,
        is_async: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            blocks: vec![BasicBlock {
                statements: vec![Statement::Line(util_stmt_span)],
                terminator: Some(Terminator::Return(Local(0))),
            }],
            locals: vec![Ty::Int],
        },
    };

    let mut function_modules = std::collections::HashMap::new();
    function_modules.insert("main".to_string(), "main".to_string());
    function_modules.insert("util_add".to_string(), "util".to_string());

    let program = MirProgram {
        functions: vec![main_fn, util_fn],
        extern_functions: vec![],
        extern_consts: vec![],
        link_libs: vec![],
        main_body: MirBody {
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
            locals: vec![Ty::Int],
        },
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
        function_modules,
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let generated = CGenerator::new().generate_modules(&program, Some(&sm));
    assert!(generated.header.contains("#ifndef PACE_PROGRAM_H"));
    assert!(
        !generated.header.contains("long long pace_main(void);"),
        "function prototypes should live in per-module headers"
    );
    let main_hdr = generated
        .module_headers
        .iter()
        .find(|(name, _)| name == "pace_mod_main.h")
        .map(|(_, content)| content.as_str())
        .expect("missing pace_mod_main.h");
    let util_hdr = generated
        .module_headers
        .iter()
        .find(|(name, _)| name == "pace_mod_util.h")
        .map(|(_, content)| content.as_str())
        .expect("missing pace_mod_util.h");
    assert!(main_hdr.contains("long long pace_main(void);"));
    assert!(util_hdr.contains("long long util_add(long long _0);"));

    assert_eq!(generated.units.len(), 3);
    let main_unit = generated.units.iter().find(|u| u.name == "main").unwrap();
    let util_unit = generated.units.iter().find(|u| u.name == "util").unwrap();
    let entry_unit = generated
        .units
        .iter()
        .find(|u| u.name == "__entry")
        .unwrap();

    assert!(main_unit.c_source.contains("#include \"pace_program.h\""));
    assert!(main_unit.c_source.contains("#line 3 \"src/main.pace\""));
    assert!(main_unit.c_source.contains("pace_main("));
    assert!(!main_unit.c_source.contains("util_add("));

    assert!(util_unit.c_source.contains("#include \"pace_program.h\""));
    assert!(util_unit.c_source.contains("#line 3 \"src/util.pace\""));
    assert!(util_unit.c_source.contains("util_add("));
    assert!(!util_unit.c_source.contains("pace_main("));

    assert!(
        entry_unit
            .c_source
            .contains("int main(int argc, char** argv)")
    );
}

#[test]
fn test_thread_local_nonatomic_arc_emission() {
    let cid = pace_hir::HirId(10);
    let mut class_defs = std::collections::HashMap::new();
    class_defs.insert(cid, vec![]);

    let program = MirProgram {
        functions: vec![],
        extern_functions: vec![],
        extern_consts: vec![],
        link_libs: vec![],
        main_body: MirBody {
            locals: vec![Ty::Class(cid), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
        struct_defs: Default::default(),
        class_defs,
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

    let code = CGenerator::new().generate(&program);
    assert!(code.contains("pace_retain_local(_0);"));
    assert!(code.contains("pace_release_local(_0);"));
}

#[test]
fn test_single_threaded_async_uses_local_arc() {
    let cid = pace_hir::HirId(1);
    let mut class_defs = std::collections::HashMap::new();
    class_defs.insert(
        cid,
        vec![pace_ty::ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: true,
            is_private: false,
        }],
    );

    let program = MirProgram {
        functions: vec![pace_mir::MirFunction {
            name: "async_helper".to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: true,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        }],
        extern_functions: vec![],
        extern_consts: vec![],
        link_libs: vec![],
        main_body: MirBody {
            locals: vec![Ty::Class(cid), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
        struct_defs: Default::default(),
        class_defs,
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

    let code = CGenerator::new().generate(&program);
    assert!(code.contains("#define pace_retain(obj) pace_retain_local(obj)"));
    assert!(code.contains("#define pace_release(obj) pace_release_local(obj)"));
    assert!(code.contains("pace_retain_local(_0);"));
    assert!(code.contains("pace_release_local(_0);"));
}

#[test]
fn test_worker_spawning_program_uses_atomic_arc() {
    let cid = pace_hir::HirId(1);
    let mut class_defs = std::collections::HashMap::new();
    class_defs.insert(
        cid,
        vec![pace_ty::ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: true,
            is_private: false,
        }],
    );

    let program = MirProgram {
        functions: vec![],
        extern_functions: vec![],
        extern_consts: vec![],
        link_libs: vec![],
        main_body: MirBody {
            locals: vec![Ty::Class(cid), Ty::Int, Ty::Void],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::BuiltinCall("pace_reactor_run_workers_closure".to_string(), vec![]),
                    ),
                    Statement::Retain(Lvalue::Local(Local(0))),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
        struct_defs: Default::default(),
        class_defs,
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

    let code = CGenerator::new().generate(&program);
    assert!(code.contains("#define pace_retain(obj) pace_retain_fast(obj)"));
    assert!(code.contains("pace_retain(_0);"));
    assert!(code.contains("pace_release(_0);"));
    assert!(!code.contains("pace_retain_local(_0);"));
}

#[test]
fn test_exact_width_c_types_emission() {
    let sid = pace_hir::HirId(1);
    let mut struct_defs = std::collections::HashMap::new();
    let rf = |name: &str, ty: Ty| pace_ty::ResolvedField {
        name: name.to_string(),
        ty,
        is_mut: false,
        is_private: false,
    };
    struct_defs.insert(
        sid,
        vec![
            rf("magic", Ty::UInt32),
            rf("version", Ty::UInt16),
            rf("flags", Ty::Int8),
            rf("scale", Ty::Float32),
            rf("count", Ty::Int32),
        ],
    );
    let program = MirProgram {
        functions: vec![],
        extern_functions: vec![pace_mir::mir::MirExternFunction {
            c_name: "c_call".to_string(),
            mangled_name: "c_call".to_string(),
            params: vec![Ty::Int32, Ty::UInt64, Ty::Float32],
            return_type: Ty::Int16,
            header: None,
        }],
        extern_consts: vec![],
        link_libs: vec![],
        main_body: MirBody {
            locals: vec![Ty::Struct(sid), Ty::Int32],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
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

    let code = CGenerator::new().generate(&program);
    assert!(code.contains("uint32_t magic;"), "missing uint32_t field");
    assert!(code.contains("uint16_t version;"), "missing uint16_t field");
    assert!(code.contains("int8_t flags;"), "missing int8_t field");
    assert!(code.contains("float scale;"), "missing float field");
    assert!(code.contains("int32_t count;"), "missing int32_t field");
    assert!(
        code.contains("int16_t c_call(int32_t, uint64_t, float);"),
        "missing exact-width extern fn prototype"
    );
}

#[test]
fn test_unboxed_result_struct_enum_and_bool_opt_in_containers() {
    use pace_hir::HirId;
    use pace_mir::Statement;
    use pace_ty::ResolvedField;
    use std::collections::HashMap;

    let sid = HirId(10);
    let eid = HirId(20);
    let mut struct_defs = HashMap::new();
    struct_defs.insert(
        sid,
        vec![ResolvedField {
            name: "x".to_string(),
            ty: Ty::Int,
            is_mut: false,
            is_private: false,
        }],
    );
    let mut enum_defs = HashMap::new();
    enum_defs.insert(eid, vec![("A".to_string(), None), ("B".to_string(), None)]);

    let res_ty = Ty::Result(Box::new(Ty::Int), Box::new(Ty::String));
    let main_body = MirBody {
        locals: vec![
            Ty::Struct(sid),                                      // _0
            Ty::Optional(Box::new(Ty::Struct(sid))),              // _1
            Ty::Enum(eid),                                        // _2
            Ty::Optional(Box::new(Ty::Enum(eid))),                // _3
            res_ty.clone(),                                       // _4
            Ty::Optional(Box::new(res_ty)),                       // _5
            Ty::Bool,                                             // _6
            Ty::List(Box::new(Ty::Optional(Box::new(Ty::Bool)))), // _7
            Ty::Optional(Box::new(Ty::Bool)),                     // _8
            Ty::Int,                                              // _9
            Ty::Void,                                             // _10
            Ty::Optional(Box::new(Ty::Void)),                     // _11 null
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                // Wrap struct, enum, result into optionals without heap allocation
                Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::Use(Local(2))),
                Statement::Assign(Lvalue::Local(Local(5)), Rvalue::Use(Local(4))),
                // Assign null
                Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(11))),
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::Use(Local(11))),
                Statement::Assign(Lvalue::Local(Local(5)), Rvalue::Use(Local(11))),
                // OptionIsSome
                Statement::Assign(Lvalue::Local(Local(6)), Rvalue::OptionIsSome(Local(1))),
                Statement::Assign(Lvalue::Local(Local(6)), Rvalue::OptionIsSome(Local(3))),
                Statement::Assign(Lvalue::Local(Local(6)), Rvalue::OptionIsSome(Local(5))),
                // List<Bool?> unboxed niche
                Statement::Assign(
                    Lvalue::Local(Local(7)),
                    Rvalue::ListNew(Ty::Optional(Box::new(Ty::Bool)), Local(9)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(10)),
                    Rvalue::BuiltinCall("pace_list_push".to_string(), vec![Local(7), Local(8)]),
                ),
                Statement::Assign(Lvalue::Local(Local(8)), Rvalue::ListGet(Local(7), Local(9))),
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
        function_modules: HashMap::new(),
        function_spans: HashMap::new(),
        thread_local_locals: HashMap::new(),
    };

    let code = CGenerator::new().generate(&program);

    // Value-struct optional for Struct?
    assert!(code.contains("typedef struct PaceOpt_struct_10 { int has_value; struct pace_10 value; } PaceOpt_struct_10;"));
    assert!(code.contains("PaceOpt_struct_10 _1 = {0, {0}};"));
    assert!(code.contains("_1 = (PaceOpt_struct_10){1, _0};"));
    assert!(code.contains("_1 = (PaceOpt_struct_10){0, {0}};"));
    assert!(code.contains("_6 = _1.has_value;"));
    assert!(!code.contains("pace_struct_10_box_alloc(_0)"));

    // Fieldless enum omits empty payload union for standard C / Windows size compatibility
    assert!(code.contains("struct pace_20 {\n    long long tag;\n};"));

    // Niche-optimized Enum? (tag == -1)
    assert!(code.contains("struct pace_20 _3 = {-1};"));
    assert!(code.contains("_3 = _2;"));
    assert!(code.contains("_3 = (struct pace_20){-1};"));
    assert!(code.contains("_6 = (_3.tag != -1);"));
    assert!(!code.contains("pace_enum_20_box_alloc(_2)"));

    // Niche-optimized Result? (is_ok == -1)
    assert!(code.contains("PaceResult _5 = {-1, NULL, NULL};"));
    assert!(code.contains("_5 = _4;"));
    assert!(code.contains("_5 = (PaceResult){-1, NULL, NULL};"));
    assert!(code.contains("_6 = (_5.is_ok != -1);"));
    assert!(!code.contains("pace_result_box_alloc(_4"));

    // Niche-optimized Bool? in List<Bool?>
    assert!(code.contains("pace_list_new(_9, NULL)"));
    assert!(code.contains("pace_list_push(_7, pace_opt_bool_to_ptr(_8))"));
    assert!(code.contains("pace_opt_bool_from_niche_ptr(pace_list_get(_7, _9))"));
    assert!(!code.contains("pace_list_push_take(_7"));
}

#[test]
fn test_stack_closure_stack_box_and_mi_async_env() {
    use pace_mir::{MirFunction, Statement};

    let closure_fn = MirFunction {
        name: "__stack_cb".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Int,
        is_async: false,
        is_inline: false,
        env_layout: Some(vec![(Local(1), Ty::String)]),
        body: MirBody {
            locals: vec![Ty::Int, Ty::String],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };
    let async_fn = MirFunction {
        name: "async_worker".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Future(Box::new(Ty::Int)),
        is_async: true,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(0))),
            }],
        },
    };
    let main_body = MirBody {
        locals: vec![
            Ty::Int,                                       // _0
            Ty::String,                                    // _1
            Ty::Closure(vec![Ty::Int], Box::new(Ty::Int)), // _2
            Ty::Ptr(Box::new(Ty::Int)),                    // _3
        ],
        blocks: vec![BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::StackMakeClosure("__stack_cb".to_string(), vec![Local(1)]),
                ),
                Statement::Assign(Lvalue::Local(Local(3)), Rvalue::StackBoxNew(Local(0))),
            ],
            terminator: None,
        }],
    };
    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![closure_fn, async_fn],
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

    let code = CGenerator::new().generate(&program);
    assert!(code.contains(
        "&(PaceClosure){ .func = (void*)__stack_cb, .env = &(struct __Env___stack_cb){ _1 } }"
    ));
    assert!(code.contains("static inline void __Env___stack_cb_deinit_closure(PaceClosure* c)"));
    assert!(code.contains("&(long long){ _0 }"));
    assert!(code.contains("pace_raw_calloc(1, sizeof(struct __AsyncEnv_async_worker))"));
    assert!(code.contains("pace_raw_free(__async_env);"));
    assert!(!code.contains(")malloc(sizeof(struct __AsyncEnv_async_worker))"));
    assert!(!code.contains("    free(__async_env);"));
}

#[test]
fn test_string_literal_escapes_c_trigraphs() {
    let body = MirBody {
        locals: vec![Ty::String],
        blocks: vec![BasicBlock {
            statements: vec![Statement::Assign(
                Lvalue::Local(Local(0)),
                Rvalue::Constant(Constant::String("\"'??' ??= ??/\"".to_string())),
            )],
            terminator: Some(Terminator::Return(Local(0))),
        }],
    };
    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![],
        main_body: body,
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
    let code = CGenerator::new().generate(&program);
    assert!(code.contains("'?\\?' ?\\?= ?\\?/"));
    assert!(!code.contains("??'"));
    assert!(!code.contains("??="));
    assert!(!code.contains("??/"));
}
