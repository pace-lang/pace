use pace_lexer::Lexer;
use pace_span::FileId;
use std::env;
use std::fs;

fn kind_name(k: &pace_lexer::TokenKind<'_>) -> String {
    let dbg = format!("{:?}", k);
    match dbg.find('(') {
        Some(idx) => dbg[..idx].to_string(),
        None => dbg,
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
        println!("FILE\t{}", path);
        let lexer = Lexer::new(&source, FileId(i as u32));
        for item in lexer {
            match item {
                Ok(tok) => {
                    println!(
                        "{}\t{}\t{}",
                        kind_name(&tok.kind),
                        tok.span.start,
                        tok.span.end
                    );
                }
                Err(err) => {
                    println!("ERR\t{}\t{}", err.span.start, err.span.end);
                }
            }
        }
    }
}
