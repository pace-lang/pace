use super::*;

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
        is_actor_method: false,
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
        is_actor_method: false,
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
        is_actor_method: false,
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
        is_actor_method: false,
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
fn test_async_fn_with_actor_first_param_spawns_fiber() {
    use pace_hir::HirId;
    use pace_mir::MirFunction;

    let actor_id = HirId(10);

    let ask_fn = MirFunction {
        name: "ask".to_string(),
        params: vec![Local(0), Local(1)],
        return_type: Ty::Future(Box::new(Ty::Int)),
        is_async: true,
        is_actor_method: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Actor(actor_id), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
    };

    let solo_async_fn = MirFunction {
        name: "solo_ask".to_string(),
        params: vec![Local(0)],
        return_type: Ty::Future(Box::new(Ty::Int)),
        is_async: true,
        is_actor_method: false,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Actor(actor_id), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
    };

    let actor_method_fn = MirFunction {
        name: "Echo_echo".to_string(),
        params: vec![Local(0), Local(1)],
        return_type: Ty::Future(Box::new(Ty::Int)),
        is_async: true,
        is_actor_method: true,
        is_inline: false,
        env_layout: None,
        body: MirBody {
            locals: vec![Ty::Actor(actor_id), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        },
    };

    let mut actor_defs = std::collections::HashSet::new();
    actor_defs.insert(actor_id);

    let program = MirProgram {
        extern_functions: vec![],
        link_libs: vec![],
        extern_consts: vec![],
        functions: vec![ask_fn, solo_async_fn, actor_method_fn],
        main_body: MirBody {
            locals: vec![],
            blocks: vec![],
        },
        struct_defs: Default::default(),
        class_defs: Default::default(),
        class_vtables: Default::default(),
        trait_vtables: Default::default(),
        trait_impls: Default::default(),
        enum_defs: Default::default(),
        type_layouts: Default::default(),
        actor_defs,
        class_parents: Default::default(),
        global_vars: vec![],
        function_modules: std::collections::HashMap::new(),
        function_spans: std::collections::HashMap::new(),
        thread_local_locals: std::collections::HashMap::new(),
    };

    let mut generator = CGenerator::new();
    let code = generator.generate(&program);

    assert!(
        code.contains("return pace_spawn_fiber(__async_body_ask, __async_env);"),
        "expected standalone async fn with actor first param to spawn fiber, got:\n{code}"
    );
    assert!(
        code.contains("return pace_spawn_fiber(__async_body_solo_ask, __async_env);"),
        "expected single-param async fn with actor param to spawn fiber (not direct_actor_self), got:\n{code}"
    );
    assert!(
        code.contains("return pace_send_actor_message((void*)_0, __async_body_Echo_echo, __async_env);"),
        "expected actual actor method to send actor message, got:\n{code}"
    );
}
