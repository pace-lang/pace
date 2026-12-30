pub(crate) use super::*;
pub(crate) use pace_hir::LoweringContext;
pub(crate) use pace_lexer::Lexer;
pub(crate) use pace_parser::Parser;

mod core;
mod diagnostics;
mod ffi_and_intrinsics;
mod modules_and_actors;

pub(crate) fn check_two_modules(secret_src: &str, main_src: &str) -> Result<(), Vec<String>> {
    let mut modules = std::collections::BTreeMap::new();
    for (name, src) in [("secret", secret_src), ("main", main_src)] {
        let lexer = Lexer::new(src, pace_span::FileId::DUMMY);
        let mut parser = Parser::new(lexer);
        let (ast, diags, _) = parser.parse_program();
        assert!(diags.is_empty(), "Parse errors in {}: {:?}", name, diags);
        modules.insert(
            pace_span::intern(name),
            pace_ast::Module {
                name: pace_span::intern(name),
                file_id: pace_span::FileId::DUMMY,
                declarations: ast,
                comments: vec![],
            },
        );
    }
    let program = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("secret"), pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let mut lowerer = LoweringContext::new();
    let hir = lowerer.lower_program(program).expect("HIR lowering failed");
    let mut tc = TypeChecker::new();
    match tc.check_program(&hir) {
        Ok(()) => Ok(()),
        Err(e) => {
            let mut msgs: Vec<String> = tc
                .reporter
                .diagnostics
                .iter()
                .map(|d| d.message.clone())
                .collect();
            msgs.push(e);
            Err(msgs)
        }
    }
}


pub(crate) fn check_single_module(src: &str) -> Vec<pace_errors::Diagnostic> {
    let mut sm = pace_span::SourceMap::new();
    let fid = sm.add_file("main.pace".to_string(), src.to_string());
    let mut p = pace_parser::Parser::new(pace_lexer::Lexer::new(src, fid));
    let (decls, diags, _) = p.parse_program();
    assert!(diags.is_empty(), "parse error: {:?}", diags);
    let mut modules = std::collections::BTreeMap::new();
    modules.insert(
        pace_span::intern("main"),
        pace_ast::Module {
            name: pace_span::intern("main"),
            file_id: fid,
            declarations: decls,
            comments: vec![],
        },
    );
    let prog = pace_ast::Program {
        modules,
        module_order: vec![pace_span::intern("main")],
        span: pace_span::Span::DUMMY,
    };
    let hir = LoweringContext::new().lower_program(prog).unwrap();
    let mut tc = TypeChecker::new();
    let _ = tc.check_program(&hir);
    tc.reporter.diagnostics
}

