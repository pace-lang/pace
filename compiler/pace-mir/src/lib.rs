pub mod builder;
pub mod mir;
pub mod opt;

pub use builder::{MirBuilder, MirTypeEnv};
pub use mir::*;

#[cfg(test)]
mod tests {
    use super::*;
    use pace_ast::BinaryOp;
    use pace_hir::{Expr, HirId};
    use pace_span::Span;
    use std::collections::HashMap;

    #[test]
    fn test_mir_builder() {
        // Simulating the HIR for: `(x + 1) + 2`
        let expr = Expr::Binary {
            left: Box::new(Expr::Binary {
                left: Box::new(Expr::Ident(
                    HirId(1),
                    pace_span::intern("x"),
                    None,
                    Span::DUMMY,
                )),
                op: BinaryOp::Add,
                right: Box::new(Expr::IntLiteral("1".to_string(), Span::DUMMY)),
                span: Span::DUMMY,
            }),
            op: BinaryOp::Add,
            right: Box::new(Expr::IntLiteral("2".to_string(), Span::DUMMY)),
            span: Span::DUMMY,
        };

        let global_fns = HashMap::new();
        let struct_defs = HashMap::new();
        let class_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let global_env = HashMap::new();
        let local_types = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();

        let global_functions_env = HashMap::new();
        let global_vars_env = HashMap::new();
        let resolved_global_names = HashMap::new();
        let empty_trait_methods = HashMap::new();

        let mut builder = MirBuilder::new(
            global_fns,
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder.locals.push(pace_ty::Ty::Int);
        builder.hir_to_local.insert(HirId(1), Local(0));

        let _result_local = builder.build_expr(&expr);
        let body = builder.finish(&[], &pace_ty::Ty::Int);

        assert_eq!(body.blocks.len(), 1);

        let stmts = &body.blocks[0].statements;
        assert_eq!(stmts.len(), 5);

        match &stmts[0] {
            Statement::Assign(_, Rvalue::Constant(Constant::Int(v))) => assert_eq!(v, "1"),
            _ => panic!("Expected IntConstant 1"),
        }

        match &stmts[1] {
            Statement::Assign(_, Rvalue::BinaryOp(BinaryOp::Add, Local(0), Local(1))) => {}
            _ => panic!("Expected Add(0, 1)"),
        }

        match &stmts[2] {
            Statement::Assign(_, Rvalue::Constant(Constant::Int(v))) => assert_eq!(v, "2"),
            _ => panic!("Expected IntConstant 2"),
        }

        match &stmts[3] {
            Statement::Assign(_, Rvalue::BinaryOp(BinaryOp::Add, Local(2), Local(3))) => {}
            _ => panic!("Expected Add(2, 3)"),
        }

        match &stmts[4] {
            Statement::Assign(_, Rvalue::Constant(Constant::Int(v))) => assert_eq!(v, "0"),
            _ => panic!("Expected IntConstant 0 for return"),
        }

        match &body.blocks[0].terminator {
            Some(Terminator::Return(Local(5))) => {}
            _ => panic!("Expected Return(_5)"),
        }
    }

    #[test]
    fn test_list_index_and_rc_field_access_retain() {
        let mut class_defs = HashMap::new();
        class_defs.insert(
            HirId(10),
            vec![pace_ty::ResolvedField {
                name: "items".to_string(),
                ty: pace_ty::Ty::List(Box::new(pace_ty::Ty::Int)),
                is_mut: false,
                is_private: false,
            }],
        );
        let mut local_types = HashMap::new();
        local_types.insert(
            HirId(1),
            pace_ty::Ty::List(Box::new(pace_ty::Ty::Class(HirId(10)))),
        );
        local_types.insert(HirId(2), pace_ty::Ty::Class(HirId(10)));

        let expr_idx = pace_hir::Expr::Index {
            target: Box::new(pace_hir::Expr::Ident(
                HirId(1),
                pace_span::intern("xs"),
                None,
                pace_span::Span::DUMMY,
            )),
            index: Box::new(pace_hir::Expr::IntLiteral(
                "0".to_string(),
                pace_span::Span::DUMMY,
            )),
            span: pace_span::Span::DUMMY,
        };
        let expr_field = pace_hir::Expr::MemberAccess {
            object: Box::new(pace_hir::Expr::Ident(
                HirId(2),
                pace_span::intern("h"),
                None,
                pace_span::Span::DUMMY,
            )),
            member: pace_span::intern("items"),
            span: pace_span::Span::DUMMY,
        };

        let struct_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let global_env = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();
        let global_functions_env = HashMap::new();
        let global_vars_env = HashMap::new();
        let resolved_global_names = HashMap::new();
        let empty_trait_methods = HashMap::new();

        let mut builder = MirBuilder::new(
            HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder
            .locals
            .push(pace_ty::Ty::List(Box::new(pace_ty::Ty::Class(HirId(10)))));
        builder.locals.push(pace_ty::Ty::Class(HirId(10)));
        builder.hir_to_local.insert(HirId(1), Local(0));
        builder.hir_to_local.insert(HirId(2), Local(1));

        let indexed = builder.build_expr(&expr_idx);
        let field_read = builder.build_expr(&expr_field);
        let stmts = &builder.blocks[0].statements;

        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Retain(Lvalue::Local(l)) if *l == indexed
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Retain(Lvalue::Local(l)) if *l == field_read
        )));
    }

    #[test]
    fn test_closure_captures_retains_and_optional_return() {
        let mut local_types = HashMap::new();
        // Captured List<int> (id 1), captured mutable int? (id 2), param cond: bool (id 3)
        local_types.insert(HirId(1), pace_ty::Ty::List(Box::new(pace_ty::Ty::Int)));
        local_types.insert(HirId(2), pace_ty::Ty::Optional(Box::new(pace_ty::Ty::Int)));
        local_types.insert(HirId(3), pace_ty::Ty::Bool);

        let block = pace_hir::Block {
            statements: vec![
                pace_hir::Stmt::Var {
                    id: HirId(2),
                    name: pace_span::intern("opt"),
                    ty: None,
                    value: Some(Expr::Null(Span::DUMMY)),
                    span: Span::DUMMY,
                },
                pace_hir::Stmt::ExprStmt(
                    Expr::Closure {
                        params: vec![pace_hir::HirClosureParam {
                            id: HirId(3),
                            name: pace_span::intern("cond"),
                            ty: Some(pace_ast::Type::Named(pace_ast::Ident {
                                name: pace_span::intern("bool"),
                                span: Span::DUMMY,
                            })),
                            span: Span::DUMMY,
                        }],
                        return_type: Some(pace_ast::Type::Optional(
                            Box::new(pace_ast::Type::Named(pace_ast::Ident {
                                name: pace_span::intern("int"),
                                span: Span::DUMMY,
                            })),
                            Span::DUMMY,
                        )),
                        body: pace_hir::ClosureBody::Block(pace_hir::Block {
                            statements: vec![
                                pace_hir::Stmt::ExprStmt(
                                    Expr::If {
                                        cond: Box::new(Expr::Ident(
                                            HirId(3),
                                            pace_span::intern("cond"),
                                            None,
                                            Span::DUMMY,
                                        )),
                                        then_block: pace_hir::Block {
                                            statements: vec![pace_hir::Stmt::Return(
                                                Some(Expr::Null(Span::DUMMY)),
                                                Span::DUMMY,
                                            )],
                                            span: Span::DUMMY,
                                        },
                                        else_block: None,
                                        span: Span::DUMMY,
                                    },
                                    Span::DUMMY,
                                ),
                                pace_hir::Stmt::Return(
                                    Some(Expr::IntLiteral("42".to_string(), Span::DUMMY)),
                                    Span::DUMMY,
                                ),
                            ],
                            span: Span::DUMMY,
                        }),
                        captured_vars: vec![HirId(1), HirId(2)],
                        span: Span::DUMMY,
                    },
                    Span::DUMMY,
                ),
            ],
            span: Span::DUMMY,
        };

        let struct_defs = HashMap::new();
        let class_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let global_env = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();
        let global_functions_env = HashMap::new();
        let global_vars_env = HashMap::new();
        let resolved_global_names = HashMap::new();
        let empty_trait_methods = HashMap::new();

        let mut builder = MirBuilder::new(
            HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder
            .locals
            .push(pace_ty::Ty::List(Box::new(pace_ty::Ty::Int)));
        builder.hir_to_local.insert(HirId(1), Local(0));
        builder.captured_vars_in_scope.insert(HirId(2));

        builder.build_block(&block);
        let closure_fn = builder
            .closure_functions
            .first()
            .expect("Closure function emitted");
        assert_eq!(
            closure_fn.return_type,
            pace_ty::Ty::Optional(Box::new(pace_ty::Ty::Int))
        );

        let outer_stmts = &builder.blocks[0].statements;
        // Boxed var coerced null into PaceOptInt before BoxNew
        assert!(outer_stmts.iter().any(|s| matches!(
            s,
            Statement::Assign(Lvalue::Local(cell), Rvalue::BoxNew(src))
                if builder.boxed_cell_locals.contains(cell)
                    && builder.locals[src.0 as usize] == pace_ty::Ty::Optional(Box::new(pace_ty::Ty::Int))
        )));
        // Captured List<int> and box cell are both retained before MakeClosure
        assert!(
            outer_stmts
                .iter()
                .any(|s| matches!(s, Statement::Retain(Lvalue::Local(Local(0)))))
        );
        assert!(outer_stmts.iter().any(|s| matches!(
            s,
            Statement::Retain(Lvalue::Local(cell)) if builder.boxed_cell_locals.contains(cell)
        )));
    }

    #[test]
    fn test_global_read_and_write_retain_rc() {
        let mut global_env = HashMap::new();
        global_env.insert(HirId(99), pace_ty::Ty::Class(HirId(10)));
        let mut resolved_global_names = HashMap::new();
        resolved_global_names.insert(HirId(99), "cfg".to_string());

        let struct_defs = HashMap::new();
        let class_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let local_types = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();
        let global_functions_env = HashMap::new();
        let mut global_vars_env = HashMap::new();
        let empty_trait_methods = HashMap::new();
        global_vars_env.insert("cfg".to_string(), pace_ty::Ty::Class(HirId(10)));

        let mut builder = MirBuilder::new(
            HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder.locals.push(pace_ty::Ty::Class(HirId(10)));
        let written =
            builder.emit_global_write("cfg".to_string(), &pace_ty::Ty::Class(HirId(10)), Local(0));
        let read_local =
            builder.build_global_read("cfg".to_string(), pace_ty::Ty::Class(HirId(10)));

        let stmts = &builder.blocks[0].statements;
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Retain(Lvalue::Local(l)) if *l == written
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::GlobalWrite(name, l) if name == "cfg" && *l == written
        )));
        assert!(stmts.iter().any(|s| matches!(
            s,
            Statement::Retain(Lvalue::Local(l)) if *l == read_local
        )));
    }

    #[test]
    fn test_break_and_continue_release_loop_scope_locals() {
        let mut local_types = HashMap::new();
        local_types.insert(HirId(1), pace_ty::Ty::Class(HirId(10)));
        local_types.insert(HirId(2), pace_ty::Ty::Class(HirId(10)));
        local_types.insert(HirId(3), pace_ty::Ty::Bool);

        let outer_block = pace_hir::Block {
            statements: vec![
                pace_hir::Stmt::Let {
                    id: HirId(1),
                    name: pace_span::intern("outer"),
                    ty: None,
                    value: None,
                    span: Span::DUMMY,
                },
                pace_hir::Stmt::ExprStmt(
                    Expr::While {
                        cond: Box::new(Expr::BoolLiteral(true, Span::DUMMY)),
                        body: pace_hir::Block {
                            statements: vec![
                                pace_hir::Stmt::Let {
                                    id: HirId(2),
                                    name: pace_span::intern("inner"),
                                    ty: None,
                                    value: None,
                                    span: Span::DUMMY,
                                },
                                pace_hir::Stmt::ExprStmt(
                                    Expr::If {
                                        cond: Box::new(Expr::Ident(
                                            HirId(3),
                                            pace_span::intern("flag"),
                                            None,
                                            Span::DUMMY,
                                        )),
                                        then_block: pace_hir::Block {
                                            statements: vec![pace_hir::Stmt::Continue(Span::DUMMY)],
                                            span: Span::DUMMY,
                                        },
                                        else_block: Some(pace_hir::Block {
                                            statements: vec![pace_hir::Stmt::Break(Span::DUMMY)],
                                            span: Span::DUMMY,
                                        }),
                                        span: Span::DUMMY,
                                    },
                                    Span::DUMMY,
                                ),
                            ],
                            span: Span::DUMMY,
                        },
                        span: Span::DUMMY,
                    },
                    Span::DUMMY,
                ),
            ],
            span: Span::DUMMY,
        };

        let struct_defs = HashMap::new();
        let class_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let global_env = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();
        let global_functions_env = HashMap::new();
        let global_vars_env = HashMap::new();
        let resolved_global_names = HashMap::new();
        let empty_trait_methods = HashMap::new();

        let mut builder = MirBuilder::new(
            HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder.locals.push(pace_ty::Ty::Bool);
        builder.hir_to_local.insert(HirId(3), Local(0));

        builder.build_block(&outer_block);
        let outer_local = *builder.hir_to_local.get(&HirId(1)).unwrap();
        let inner_local = *builder.hir_to_local.get(&HirId(2)).unwrap();
        let body = builder.finish(&[], &pace_ty::Ty::Void);

        // Both the continue branch (Goto cond_bb = 1) and break branch (Goto merge_bb = 3)
        // must release `inner_local` right before jumping, without releasing `outer_local`.
        let releases_before_goto = |target_bb: u32| -> bool {
            body.blocks.iter().any(|b| {
                matches!(b.terminator, Some(Terminator::Goto(bb)) if bb.0 == target_bb)
                    && b.statements.iter().any(|s| {
                        matches!(
                            s,
                            Statement::Release(Lvalue::Local(l)) if *l == inner_local
                        )
                    })
                    && !b.statements.iter().any(|s| {
                        matches!(
                            s,
                            Statement::Release(Lvalue::Local(l)) if *l == outer_local
                        )
                    })
            })
        };
        assert!(
            releases_before_goto(1),
            "continue must release inner_local before Goto(cond_bb)"
        );
        assert!(
            releases_before_goto(3),
            "break must release inner_local before Goto(merge_bb)"
        );
    }

    #[test]
    fn test_move_elision_for_fresh_rc_let_binding() {
        let mut local_types = HashMap::new();
        local_types.insert(HirId(1), pace_ty::Ty::String);
        let struct_defs = HashMap::new();
        let class_defs = HashMap::new();
        let class_vtables = HashMap::new();
        let enum_defs = HashMap::new();
        let global_env = HashMap::new();
        let named_types = HashMap::new();
        let static_fields_env = HashMap::new();
        let methods_env = HashMap::new();
        let class_parents = HashMap::new();
        let global_functions_env = HashMap::new();
        let global_vars_env = HashMap::new();
        let resolved_global_names = HashMap::new();
        let empty_trait_methods = HashMap::new();

        let block = pace_hir::Block {
            statements: vec![pace_hir::Stmt::Let {
                id: HirId(1),
                name: pace_span::intern("s"),
                ty: None,
                value: Some(pace_hir::Expr::StringLiteral(
                    "\"hello\"".to_string(),
                    Span::DUMMY,
                )),
                span: Span::DUMMY,
            }],
            span: Span::DUMMY,
        };

        let mut builder = MirBuilder::new(
            HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &class_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        builder.scope_stack.push(Vec::new());
        builder.defer_stack.push(Vec::new());
        builder.build_block(&block);
        let body = builder.finish(&[], &pace_ty::Ty::Void);
        let retain_count = body
            .blocks
            .iter()
            .flat_map(|b| &b.statements)
            .filter(|s| matches!(s, Statement::Retain(_)))
            .count();
        let temp_release_count = body
            .blocks
            .iter()
            .flat_map(|b| &b.statements)
            .filter(|s| matches!(s, Statement::Release(Lvalue::Local(l)) if *l == Local(0)))
            .count();
        assert_eq!(
            retain_count, 0,
            "fresh string let-binding should move without Retain"
        );
        assert_eq!(
            temp_release_count, 0,
            "moved temporary Local(0) must not be released"
        );
    }

    #[test]
    fn test_extra_releases_skips_unreachable_then_branch_local_on_else_return() {
        let local_types = std::collections::HashMap::new();
        let class_defs = std::collections::HashMap::new();
        let struct_defs = std::collections::HashMap::new();
        let enum_defs = std::collections::HashMap::new();
        let global_env = std::collections::HashMap::new();
        let named_types = std::collections::HashMap::new();
        let static_fields_env = std::collections::HashMap::new();
        let methods_env = std::collections::HashMap::new();
        let class_parents = std::collections::HashMap::new();
        let global_functions_env = std::collections::HashMap::new();
        let global_vars_env = std::collections::HashMap::new();
        let resolved_global_names = std::collections::HashMap::new();
        let empty_vtables = std::collections::HashMap::new();
        let empty_trait_methods = std::collections::HashMap::new();

        let mut builder = MirBuilder::new(
            std::collections::HashMap::new(),
            MirTypeEnv {
                struct_defs: &struct_defs,
                class_defs: &class_defs,
                class_vtables: &empty_vtables,
                enum_defs: &enum_defs,
                global_env: &global_env,
                local_types: &local_types,
                named_types: &named_types,
                static_fields_env: &static_fields_env,
                methods_env: &methods_env,
                class_parents: &class_parents,
                global_functions_env: &global_functions_env,
                global_vars_env: &global_vars_env,
                resolved_global_names: &resolved_global_names,
                trait_methods: &empty_trait_methods,
            },
        );
        let cond_local = builder.new_local(pace_ty::Ty::Bool);
        let then_only_rc = builder.new_local(pace_ty::Ty::String);
        let else_ret = builder.new_local(pace_ty::Ty::String);

        let then_bb = builder.new_block();
        let else_bb = builder.new_block();

        builder.blocks[0].terminator = Some(Terminator::Branch {
            cond: cond_local,
            then_block: then_bb,
            else_block: else_bb,
        });

        builder.current_block = then_bb;
        builder.push_stmt(Statement::Assign(
            Lvalue::Local(then_only_rc),
            Rvalue::Constant(Constant::String("then".to_string())),
        ));
        builder.blocks[then_bb.0 as usize].terminator = Some(Terminator::Return(then_only_rc));

        builder.current_block = else_bb;
        builder.push_stmt(Statement::Assign(
            Lvalue::Local(else_ret),
            Rvalue::Constant(Constant::String("else".to_string())),
        ));
        builder.blocks[else_bb.0 as usize].terminator = Some(Terminator::Return(else_ret));

        let body = builder.finish(&[cond_local], &pace_ty::Ty::String);
        let else_releases_then_local = body.blocks[else_bb.0 as usize]
            .statements
            .iter()
            .any(|s| matches!(s, Statement::Release(Lvalue::Local(l)) if *l == then_only_rc));
        assert!(
            !else_releases_then_local,
            "else-branch return must not emit Release for a local only assigned in then-branch"
        );
    }
}
