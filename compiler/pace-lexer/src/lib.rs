pub mod lexer;
pub mod token;

pub use lexer::{LexError, Lexer, Token};
pub use token::TokenKind;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keywords_and_identifiers() {
        let source = "let user_name = class";
        let mut lexer = Lexer::new(source, pace_span::FileId::DUMMY);

        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::Let);
        assert_eq!(
            lexer.next().unwrap().unwrap().kind,
            TokenKind::Ident("user_name")
        );
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::Eq);
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::Class);
        assert!(lexer.next().is_none());
    }

    #[test]
    fn test_literals() {
        let source = r#"42 3.14 "hello pace""#;
        let mut lexer = Lexer::new(source, pace_span::FileId::DUMMY);

        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::Int("42"));
        assert_eq!(
            lexer.next().unwrap().unwrap().kind,
            TokenKind::Float("3.14")
        );
        assert_eq!(
            lexer.next().unwrap().unwrap().kind,
            TokenKind::String(r#""hello pace""#)
        );
        assert!(lexer.next().is_none());
    }

    #[test]
    fn test_operators() {
        let source = "?? ?. == => ->";
        let mut lexer = Lexer::new(source, pace_span::FileId::DUMMY);

        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::NullCoalesce);
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::OptChain);
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::EqEq);
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::FatArrow);
        assert_eq!(lexer.next().unwrap().unwrap().kind, TokenKind::Arrow);
        assert!(lexer.next().is_none());
    }

    #[test]
    fn test_nested_string_in_interpolation() {
        let source = r#""${b ?? "none"}" "${a ?? "x}y"}""#;
        let mut lexer = Lexer::new(source, pace_span::FileId::DUMMY);

        assert_eq!(
            lexer.next().unwrap().unwrap().kind,
            TokenKind::String(r#""${b ?? "none"}""#)
        );
        assert_eq!(
            lexer.next().unwrap().unwrap().kind,
            TokenKind::String(r#""${a ?? "x}y"}""#)
        );
        assert!(lexer.next().is_none());
    }

    #[test]
    fn test_crlf_lexing() {
        let source = "/// doc\r\nlet x = 1\r\n// cmt\r\nlet y = 2\r\n";
        let lexer = Lexer::new(source, pace_span::FileId::DUMMY);
        let tokens: Vec<_> = lexer
            .collect::<Result<Vec<_>, _>>()
            .expect("CRLF should lex cleanly");
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t.kind, TokenKind::DocComment("/// doc")))
        );
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t.kind, TokenKind::Comment("// cmt")))
        );
    }

    #[test]
    fn test_radix_literals_digit_separators_and_block_comments() {
        let source = "0xFF_00 0b1010_0101 0o755 1_000_000 1_000.5_0 /* outer /* inner */ end */ 42";
        let tokens: Vec<_> = Lexer::new(source, pace_span::FileId::DUMMY)
            .collect::<Result<Vec<_>, _>>()
            .expect("should lex radix literals, separators, and block comments");
        let kinds: Vec<_> = tokens.into_iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Int("0xFF_00"),
                TokenKind::Int("0b1010_0101"),
                TokenKind::Int("0o755"),
                TokenKind::Int("1_000_000"),
                TokenKind::Float("1_000.5_0"),
                TokenKind::Comment("/* outer /* inner */ end */"),
                TokenKind::Int("42"),
            ]
        );
    }

    #[test]
    fn test_raw_and_multiline_strings() {
        let source = r##"r"C:\new\path" """line1
line2""""##;
        let tokens: Vec<_> = Lexer::new(source, pace_span::FileId::DUMMY)
            .collect::<Result<Vec<_>, _>>()
            .expect("should lex raw and multiline strings");
        let kinds: Vec<_> = tokens.into_iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::RawString(r#"r"C:\new\path""#),
                TokenKind::MultiLineString("\"\"\"line1\nline2\"\"\""),
            ]
        );
    }
}
