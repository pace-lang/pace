    use super::*;
    use crate::mir::{BasicBlock, BasicBlockId, Constant};

    fn make_trivial_program(functions: Vec<MirFunction>, main_body: MirBody) -> MirProgram {
        let cid = HirId(1);
        let mut class_defs = HashMap::new();
        class_defs.insert(
            cid,
            vec![pace_ty::ResolvedField {
                name: "x".to_string(),
                ty: Ty::Int,
                is_mut: true,
                is_private: false,
            }],
        );
        MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions,
            main_body,
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
            struct_defs: HashMap::new(),
            class_defs,
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            actor_defs: HashSet::new(),
            class_parents: HashMap::new(),
        }
    }

    #[test]
    fn test_escape_reassigned_alias_not_stack_allocated() {
        let cid = HirId(1);
        // local 0: cond (Bool), local 1: _tmp0, local 2: p (def_count == 2), local 3: _tmp1
        let func = MirFunction {
            name: "make_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Class(cid),
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Bool, Ty::Class(cid), Ty::Class(cid), Ty::Class(cid)],
                blocks: vec![
                    BasicBlock {
                        statements: vec![
                            Statement::Assign(
                                Lvalue::Local(Local(1)),
                                Rvalue::Instantiate(Ty::Class(cid), vec![]),
                            ),
                            Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Use(Local(1))),
                            Statement::Retain(Lvalue::Local(Local(2))),
                        ],
                        terminator: Some(Terminator::Branch {
                            cond: Local(0),
                            then_block: BasicBlockId(1),
                            else_block: BasicBlockId(2),
                        }),
                    },
                    BasicBlock {
                        statements: vec![
                            Statement::Assign(
                                Lvalue::Local(Local(3)),
                                Rvalue::Instantiate(Ty::Class(cid), vec![]),
                            ),
                            Statement::Release(Lvalue::Local(Local(2))),
                            Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Use(Local(3))),
                        ],
                        terminator: Some(Terminator::Goto(BasicBlockId(2))),
                    },
                    BasicBlock {
                        statements: vec![],
                        terminator: Some(Terminator::Return(Local(2))),
                    },
                ],
            },
        };

        let mut prog = make_trivial_program(
            vec![func],
            MirBody {
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
                locals: vec![Ty::Int],
            },
        );
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.functions[0].body.blocks[0].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
        assert!(matches!(
            prog.functions[0].body.blocks[1].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_callee_with_retain_prevents_stack_instantiation() {
        let cid = HirId(1);
        let reader = MirFunction {
            name: "read_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Class(cid), Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Retain(Lvalue::Local(Local(1))),
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::FieldAccess(Local(1), "x".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        };

        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(cid), vec![]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("read_pt".to_string(), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        let mut prog = make_trivial_program(vec![reader], main_body);
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.main_body.blocks[0].statements[0],
            Statement::Assign(_, Rvalue::Instantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_non_escaping_local_stays_stack_allocated() {
        let cid = HirId(1);
        let getter = MirFunction {
            name: "sum_pt".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    )],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };

        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Int, Ty::Int],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::Constant(Constant::Int("7".to_string())),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(0)),
                        Rvalue::Instantiate(Ty::Class(cid), vec![Local(2)]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::GlobalCall("sum_pt".to_string(), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(1))),
            }],
        };

        let mut prog = make_trivial_program(vec![getter], main_body);
        EscapeAnalyzer::new().optimize_program(&mut prog);

        assert!(matches!(
            prog.main_body.blocks[0].statements[1],
            Statement::Assign(_, Rvalue::StackInstantiate(_, _))
        ));
    }

    #[test]
    fn test_escape_multi_block_and_pure_check() {
        let cid = HirId(1);
        let main_body = MirBody {
            locals: vec![Ty::Class(cid), Ty::Bool, Ty::Int],
            blocks: vec![
                BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::Constant(Constant::Int("7".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Instantiate(Ty::Class(cid), vec![Local(2)]),
                        ),
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::OptionIsSome(Local(0))),
                    ],
                    terminator: Some(Terminator::Branch {
                        cond: Local(1),
                        then_block: BasicBlockId(1),
                        else_block: BasicBlockId(2),
                    }),
                },
                BasicBlock {
                    statements: vec![Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::FieldAccess(Local(0), "x".to_string()),
                    )],
                    terminator: Some(Terminator::Goto(BasicBlockId(2))),
                },
                BasicBlock {
                    statements: vec![Statement::Release(Lvalue::Local(Local(0)))],
                    terminator: Some(Terminator::Return(Local(2))),
                },
            ],
        };

        let mut prog = make_trivial_program(vec![], main_body);
        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        assert!(matches!(
            prog.main_body.blocks[0].statements[1],
            Statement::Assign(_, Rvalue::StackInstantiate(_, _))
        ));
    }

    #[test]
    fn test_elides_borrowed_list_get_retain_release() {
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![],
            main_body: MirBody {
                locals: vec![Ty::List(Box::new(Ty::String)), Ty::Int, Ty::String, Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(2)),
                            Rvalue::ListGet(Local(0), Local(1)),
                        ),
                        Statement::Retain(Lvalue::Local(Local(2))),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::FieldAccess(Local(2), "len".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(2))),
                    ],
                    terminator: Some(Terminator::Return(Local(3))),
                }],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(!stmts.iter().any(|s| matches!(s, Statement::Retain(_))));
        assert!(!stmts.iter().any(|s| matches!(s, Statement::Release(_))));
    }

    #[test]
    fn test_does_not_elide_across_mutating_list_builtin_or_alias() {
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![],
            main_body: MirBody {
                locals: vec![
                    Ty::List(Box::new(Ty::String)),
                    Ty::List(Box::new(Ty::String)),
                    Ty::Int,
                    Ty::String,
                    Ty::Void,
                    Ty::Int,
                ],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(Lvalue::Local(Local(1)), Rvalue::Use(Local(0))),
                        Statement::Assign(
                            Lvalue::Local(Local(3)),
                            Rvalue::ListGet(Local(0), Local(2)),
                        ),
                        Statement::Retain(Lvalue::Local(Local(3))),
                        Statement::Assign(
                            Lvalue::Local(Local(4)),
                            Rvalue::BuiltinCall("pace_list_clear".to_string(), vec![Local(1)]),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(5)),
                            Rvalue::FieldAccess(Local(3), "len".to_string()),
                        ),
                        Statement::Release(Lvalue::Local(Local(3))),
                    ],
                    terminator: Some(Terminator::Return(Local(5))),
                }],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(!EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(stmts.iter().any(|s| matches!(s, Statement::Retain(_))));
        assert!(stmts.iter().any(|s| matches!(s, Statement::Release(_))));
    }

    #[test]
    fn test_stack_allocates_nontrivial_class_with_deinit_and_rc_field() {
        let cid = HirId(42);
        let mut class_defs = HashMap::new();
        class_defs.insert(
            cid,
            vec![pace_ty::ResolvedField {
                name: "label".to_string(),
                ty: Ty::String,
                is_private: false,
                is_mut: false,
            }],
        );
        let mut prog = make_trivial_program(
            vec![],
            MirBody {
                locals: vec![Ty::String, Ty::Class(cid), Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Instantiate(Ty::Class(cid), vec![Local(0)]),
                        ),
                        Statement::Release(Lvalue::Local(Local(1))),
                    ],
                    terminator: Some(Terminator::Return(Local(2))),
                }],
            },
        );
        prog.class_defs = class_defs;

        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));
        let stmts = &prog.main_body.blocks[0].statements;
        assert!(matches!(
            &stmts[0],
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::StackInstantiate(Ty::Class(id), _)) if *id == cid
        ));
        assert!(matches!(
            &stmts[1],
            Statement::Assign(_, Rvalue::GlobalCall(name, args)) if name == "pace_42_deinit" && args == &vec![Local(1)]
        ));
    }

    #[test]
    fn test_thread_local_locals_excludes_escaping_in_actor_program() {
        let actor_id = HirId(99);
        let class_id = HirId(100);
        let mut class_defs = HashMap::new();
        class_defs.insert(class_id, vec![]);
        let mut actor_defs = HashSet::new();
        actor_defs.insert(actor_id);

        let sync_fn = MirFunction {
            name: "sync_work".to_string(),
            params: vec![],
            return_type: Ty::Class(class_id),
            is_async: false,
            is_inline: false,
            env_layout: None,
            body: MirBody {
                locals: vec![Ty::String, Ty::Class(class_id)],
                blocks: vec![BasicBlock {
                    statements: vec![
                        Statement::Assign(
                            Lvalue::Local(Local(0)),
                            Rvalue::Constant(crate::mir::Constant::String("\"hi\"".to_string())),
                        ),
                        Statement::Assign(
                            Lvalue::Local(Local(1)),
                            Rvalue::Instantiate(Ty::Class(class_id), vec![]),
                        ),
                    ],
                    terminator: Some(Terminator::Return(Local(1))),
                }],
            },
        };
        let mut prog = make_trivial_program(
            vec![sync_fn],
            MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        );
        prog.class_defs = class_defs;
        prog.actor_defs = actor_defs;

        EscapeAnalyzer::new().optimize_program(&mut prog);
        assert!(
            prog.thread_local_locals.is_empty(),
            "thread_local_locals must remain empty so all heap ARC stays atomic"
        );
    }

    #[test]
    fn test_promotes_non_escaping_closure_and_box_to_stack() {
        let closure_fn = MirFunction {
            name: "__closure_add".to_string(),
            params: vec![Local(0)],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: Some(vec![(Local(0), Ty::Int)]),
            body: MirBody {
                locals: vec![Ty::Int],
                blocks: vec![BasicBlock {
                    statements: vec![],
                    terminator: Some(Terminator::Return(Local(0))),
                }],
            },
        };
        let rc_closure_fn = MirFunction {
            name: "__closure_rc".to_string(),
            params: vec![],
            return_type: Ty::Int,
            is_async: false,
            is_inline: false,
            env_layout: Some(vec![(Local(0), Ty::String)]),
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
                Ty::Closure(vec![Ty::Int], Box::new(Ty::Int)), // _1 non-escaping closure
                Ty::Int,                                       // _2 call result
                Ty::String,                                    // _3 RC capture
                Ty::Closure(vec![], Box::new(Ty::Int)),        // _4 non-escaping RC closure
                Ty::Ptr(Box::new(Ty::Int)),                    // _5 non-escaping box
                Ty::Ptr(Box::new(Ty::Int)),                    // _6 escaping box
                Ty::Int,                                       // _7 box get result
            ],
            blocks: vec![BasicBlock {
                statements: vec![
                    Statement::Assign(
                        Lvalue::Local(Local(1)),
                        Rvalue::MakeClosure("__closure_add".to_string(), vec![Local(0)]),
                    ),
                    Statement::Assign(
                        Lvalue::Local(Local(2)),
                        Rvalue::Call(Local(1), vec![Local(0)]),
                    ),
                    Statement::Release(Lvalue::Local(Local(1))),
                    Statement::Assign(
                        Lvalue::Local(Local(4)),
                        Rvalue::MakeClosure("__closure_rc".to_string(), vec![Local(3)]),
                    ),
                    Statement::Assign(Lvalue::Local(Local(2)), Rvalue::Call(Local(4), vec![])),
                    Statement::Release(Lvalue::Local(Local(4))),
                    Statement::Assign(Lvalue::Local(Local(5)), Rvalue::BoxNew(Local(0))),
                    Statement::Assign(Lvalue::Local(Local(7)), Rvalue::BoxGet(Local(5), Ty::Int)),
                    Statement::BoxSet(Local(5), Local(2)),
                    Statement::Release(Lvalue::Local(Local(5))),
                    // Escaping box (returned)
                    Statement::Assign(Lvalue::Local(Local(6)), Rvalue::BoxNew(Local(0))),
                ],
                terminator: Some(Terminator::Return(Local(6))),
            }],
        };

        let mut prog = make_trivial_program(vec![closure_fn, rc_closure_fn], main_body);
        assert!(EscapeAnalyzer::new().optimize_program(&mut prog));

        let stmts = &prog.main_body.blocks[0].statements;
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(1)), Rvalue::StackMakeClosure(n, _)) if n == "__closure_add"
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(4)), Rvalue::StackMakeClosure(n, _)) if n == "__closure_rc"
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(_, Rvalue::GlobalCall(n, args))
                if n == "__Env___closure_rc_deinit_closure" && args == &vec![Local(4)]
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(5)), Rvalue::StackBoxNew(Local(0)))
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(Local(6)), Rvalue::BoxNew(Local(0)))
        )));
    }
