pub mod builder;
pub mod mir;
pub mod opt;

pub use builder::MirBuilder;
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

        let mut builder = MirBuilder::new(
            global_fns,
            &struct_defs,
            &class_defs,
            &class_vtables,
            &enum_defs,
            &global_env,
            &local_types,
            &named_types,
            &static_fields_env,
            &methods_env,
            &class_parents,
            &global_functions_env,
            &global_vars_env,
            &resolved_global_names,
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
        local_types.insert(HirId(1), pace_ty::Ty::List(Box::new(pace_ty::Ty::Class(HirId(10)))));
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

        let mut builder = MirBuilder::new(
            HashMap::new(),
            &struct_defs,
            &class_defs,
            &class_vtables,
            &enum_defs,
            &global_env,
            &local_types,
            &named_types,
            &static_fields_env,
            &methods_env,
            &class_parents,
            &global_functions_env,
            &global_vars_env,
            &resolved_global_names,
        );
        builder.locals.push(pace_ty::Ty::List(Box::new(pace_ty::Ty::Class(HirId(10)))));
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
}
