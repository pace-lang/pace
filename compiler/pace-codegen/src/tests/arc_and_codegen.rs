use super::*;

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
        is_actor_method: false,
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
        is_actor_method: false,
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
            is_actor_method: false,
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
        is_actor_method: false,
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
        is_actor_method: false,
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
