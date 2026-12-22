use pace_ast::Decl;
use pace_lexer::Lexer;
use pace_parser::Parser;
use pace_span::FileId;
use std::env;
use std::fs;

fn decl_kind_and_name(d: &Decl) -> (&'static str, String) {
    match d {
        Decl::Import { .. } => ("Import", String::new()),
        Decl::Let { name, .. } => ("Let", name.name.to_string()),
        Decl::Var { name, .. } => ("Var", name.name.to_string()),
        Decl::Const { name, .. } => ("Const", name.name.to_string()),
        Decl::ExternConst { name, .. } => ("ExternConst", name.name.to_string()),
        Decl::ExternBlock { .. } => ("ExternBlock", String::new()),
        Decl::Function { name, .. } => ("Function", name.name.to_string()),
        Decl::Struct { name, .. } => ("Struct", name.name.to_string()),
        Decl::Class { name, .. } => ("Class", name.name.to_string()),
        Decl::Actor { name, .. } => ("Actor", name.name.to_string()),
        Decl::Trait { name, .. } => ("Trait", name.name.to_string()),
        Decl::Extension { name, .. } => (
            "Extension",
            name.map(|n| n.name.to_string()).unwrap_or_default(),
        ),
        Decl::Enum { name, .. } => ("Enum", name.name.to_string()),
        Decl::TypeAlias { name, .. } => ("TypeAlias", name.name.to_string()),
        Decl::Expr(_, _) => ("Expr", String::new()),
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    for (i, path) in args.iter().enumerate() {
        let source = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                println!("ERROR\t{}\t{}", path, e);
                continue;
            }
        };
        let lexer = Lexer::new(&source, FileId(i as u32));
        let mut parser = Parser::new(lexer);
        let (decls, diags, _) = parser.parse_program();
        println!("FILE\t{}\t{}\t{}", path, decls.len(), diags.len());
        for d in &decls {
            let (kind, name) = decl_kind_and_name(d);
            let sp = d.span();
            println!("{}\t{}\t{}\t{}", kind, name, sp.start, sp.end);
        }
    }
}
