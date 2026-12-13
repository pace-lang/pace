use logos::Logos;

fn scan_string_body(bytes: &[u8], pos: &mut usize) -> bool {
    while *pos < bytes.len() {
        let b = bytes[*pos];
        if b == b'\\' {
            *pos += 1;
            if *pos < bytes.len() {
                *pos += 1;
            } else {
                return false;
            }
        } else if b == b'"' {
            *pos += 1;
            return true;
        } else if b == b'$' && *pos + 1 < bytes.len() && bytes[*pos + 1] == b'{' {
            *pos += 2;
            let mut depth = 1usize;
            while *pos < bytes.len() && depth > 0 {
                if bytes[*pos] == b'"' {
                    *pos += 1;
                    if !scan_string_body(bytes, pos) {
                        return false;
                    }
                } else if bytes[*pos] == b'{' {
                    depth += 1;
                    *pos += 1;
                } else if bytes[*pos] == b'}' {
                    depth -= 1;
                    *pos += 1;
                } else {
                    *pos += 1;
                }
            }
            if depth > 0 {
                return false;
            }
        } else {
            *pos += 1;
        }
    }
    false
}

fn lex_string<'a>(lex: &mut logos::Lexer<'a, TokenKind<'a>>) -> Option<&'a str> {
    let rem = lex.remainder().as_bytes();
    let mut pos = 0;
    if scan_string_body(rem, &mut pos) {
        lex.bump(pos);
        Some(lex.slice())
    } else {
        None
    }
}

fn lex_raw_string<'a>(lex: &mut logos::Lexer<'a, TokenKind<'a>>) -> Option<&'a str> {
    let rem = lex.remainder().as_bytes();
    let mut pos = 0;
    while pos < rem.len() {
        if rem[pos] == b'"' {
            pos += 1;
            lex.bump(pos);
            return Some(lex.slice());
        }
        pos += 1;
    }
    None
}

fn lex_multiline_string<'a>(lex: &mut logos::Lexer<'a, TokenKind<'a>>) -> Option<&'a str> {
    let rem = lex.remainder().as_bytes();
    let mut pos = 0;
    while pos < rem.len() {
        if rem[pos] == b'\\' {
            pos += 1;
            if pos < rem.len() {
                pos += 1;
            } else {
                return None;
            }
        } else if rem[pos] == b'"'
            && pos + 2 < rem.len()
            && rem[pos + 1] == b'"'
            && rem[pos + 2] == b'"'
        {
            pos += 3;
            lex.bump(pos);
            return Some(lex.slice());
        } else {
            pos += 1;
        }
    }
    None
}

fn lex_block_comment<'a>(lex: &mut logos::Lexer<'a, TokenKind<'a>>) -> Option<&'a str> {
    let rem = lex.remainder().as_bytes();
    let mut pos = 0;
    let mut depth = 1usize;
    while pos < rem.len() {
        if rem[pos] == b'/' && pos + 1 < rem.len() && rem[pos + 1] == b'*' {
            depth += 1;
            pos += 2;
        } else if rem[pos] == b'*' && pos + 1 < rem.len() && rem[pos + 1] == b'/' {
            depth -= 1;
            pos += 2;
            if depth == 0 {
                lex.bump(pos);
                return Some(lex.slice());
            }
        } else {
            pos += 1;
        }
    }
    None
}

#[derive(Logos, Debug, PartialEq, Clone)]
#[logos(skip r"[ \t\r\n\f]+")] // Skip whitespace
pub enum TokenKind<'a> {
    // Comments
    #[regex(r"//[^\r\n]*", |lex| lex.slice(), allow_greedy = true)]
    #[token("/*", lex_block_comment)]
    Comment(&'a str),
    // Declarations
    #[token("let")]
    Let,
    #[token("const")]
    Const,
    #[token("var")]
    Var,
    #[token("fn")]
    Fn,
    #[token("struct")]
    Struct,
    #[token("class")]
    Class,
    #[token("actor")]
    Actor,
    #[token("trait")]
    Trait,
    #[token("enum")]
    Enum,
    #[token("type")]
    Type,
    #[token("static")]
    Static,

    // Control Flow
    #[token("if")]
    If,
    #[token("else")]
    Else,
    #[token("while")]
    While,
    #[token("for")]
    For,
    #[token("in")]
    In,
    #[token("match")]
    Match,
    #[token("break")]
    Break,
    #[token("continue")]
    Continue,
    #[token("defer")]
    Defer,
    #[token("return")]
    Return,

    // Memory / Type
    #[token("is")]
    Is,
    #[token("as")]
    As,
    #[token("with")]
    With,
    #[token("dyn")]
    Dyn,
    #[token("extends")]
    Extends,
    #[token("super")]
    Super,

    // Modules
    #[token("import")]
    Import,

    // Errors: traditional exceptions are intentionally disallowed in Pace in favor of Result<T, E>.
    // These keywords remain reserved to provide informative compiler diagnostics when encountered.
    #[token("throw")]
    Throw,
    #[token("try")]
    Try,
    #[token("catch")]
    Catch,

    // Concurrency
    #[token("async")]
    Async,
    #[token("await")]
    Await,

    // FFI
    #[token("extern")]
    Extern,
    #[token("unsafe")]
    Unsafe,

    // Null Safety
    #[token("null")]
    Null,

    // Visibility
    #[token("private")]
    Private,

    // Identifiers
    #[regex(r"[a-zA-Z_][a-zA-Z0-9_]*", |lex| lex.slice())]
    Ident(&'a str),

    // Literals
    #[regex(r"[0-9][0-9_]*\.[0-9][0-9_]*", |lex| lex.slice())]
    Float(&'a str),

    #[regex(r"0[xX][0-9a-fA-F][0-9a-fA-F_]*|0[bB][01][01_]*|0[oO][0-7][0-7_]*|[0-9][0-9_]*", |lex| lex.slice())]
    Int(&'a str),

    #[token("r\"", lex_raw_string)]
    RawString(&'a str),

    #[token("\"\"\"", lex_multiline_string)]
    MultiLineString(&'a str),

    #[token("\"", lex_string)]
    String(&'a str),

    // Doc Comments
    #[regex(r"///[^\r\n]*", |lex| lex.slice(), allow_greedy = true)]
    DocComment(&'a str),

    // Operators & Punctuation
    #[token("(")]
    LParen,
    #[token(")")]
    RParen,
    #[token("{")]
    LBrace,
    #[token("}")]
    RBrace,
    #[token("[")]
    LBracket,
    #[token("]")]
    RBracket,
    #[token(",")]
    Comma,
    #[token(".")]
    Dot,
    #[token("..")]
    DotDot,
    #[token("..=")]
    DotDotEq,
    #[token(":")]
    Colon,
    #[token(";")]
    Semi,

    #[token("=")]
    Eq,
    #[token("==")]
    EqEq,
    #[token("!=")]
    NotEq,
    #[token("<")]
    Lt,
    #[token("<=")]
    LtEq,
    #[token("<<")]
    Shl,
    #[token("<<=")]
    ShlEq,
    #[token(">")]
    Gt,
    #[token(">=")]
    GtEq,
    #[token(">>")]
    Shr,
    #[token(">>=")]
    ShrEq,

    #[token("+")]
    Plus,
    #[token("+=")]
    PlusEq,
    #[token("-")]
    Minus,
    #[token("-=")]
    MinusEq,
    #[token("*")]
    Star,
    #[token("*=")]
    StarEq,
    #[token("/")]
    Slash,
    #[token("/=")]
    SlashEq,
    #[token("%")]
    Percent,
    #[token("%=")]
    PercentEq,

    #[token("&&")]
    AndAnd,
    #[token("&")]
    Amp,
    #[token("&=")]
    AmpEq,
    #[token("||")]
    OrOr,
    #[token("|")]
    Pipe,
    #[token("|=")]
    PipeEq,
    #[token("^")]
    Caret,
    #[token("^=")]
    CaretEq,
    #[token("!")]
    Bang,

    #[token("??")]
    NullCoalesce,
    #[token("?.")]
    OptChain,
    #[token("?[")]
    OptIndex,
    #[token("?")]
    Question,

    #[token("=>")]
    FatArrow,
    #[token("->")]
    Arrow,
    #[token("@")]
    At,
}

impl<'a> TokenKind<'a> {
    pub fn display_name(&self) -> &'static str {
        match self {
            TokenKind::Let => "'let'",
            TokenKind::Var => "'var'",
            TokenKind::Const => "'const'",
            TokenKind::Fn => "'fn'",
            TokenKind::Struct => "'struct'",
            TokenKind::Class => "'class'",
            TokenKind::Actor => "'actor'",
            TokenKind::Trait => "'trait'",
            TokenKind::Enum => "'enum'",
            TokenKind::Type => "'type'",
            TokenKind::Static => "'static'",
            TokenKind::If => "'if'",
            TokenKind::Else => "'else'",
            TokenKind::While => "'while'",
            TokenKind::For => "'for'",
            TokenKind::In => "'in'",
            TokenKind::Match => "'match'",
            TokenKind::Break => "'break'",
            TokenKind::Continue => "'continue'",
            TokenKind::Defer => "'defer'",
            TokenKind::Return => "'return'",
            TokenKind::Is => "'is'",
            TokenKind::As => "'as'",
            TokenKind::With => "'with'",
            TokenKind::Dyn => "'dyn'",
            TokenKind::Extends => "'extends'",
            TokenKind::Super => "'super'",
            TokenKind::Import => "'import'",
            TokenKind::Throw => "'throw'",
            TokenKind::Try => "'try'",
            TokenKind::Catch => "'catch'",
            TokenKind::Async => "'async'",
            TokenKind::Await => "'await'",
            TokenKind::Extern => "'extern'",
            TokenKind::Unsafe => "'unsafe'",
            TokenKind::Null => "'null'",
            TokenKind::Private => "'private'",
            TokenKind::Ident(_) => "identifier",
            TokenKind::Float(_) => "float literal",
            TokenKind::Int(_) => "integer literal",
            TokenKind::RawString(_)
            | TokenKind::MultiLineString(_)
            | TokenKind::String(_) => "string literal",
            TokenKind::DocComment(_) => "doc comment",
            TokenKind::Comment(_) => "comment",
            TokenKind::LParen => "'('",
            TokenKind::RParen => "')'",
            TokenKind::LBrace => "'{'",
            TokenKind::RBrace => "'}'",
            TokenKind::LBracket => "'['",
            TokenKind::RBracket => "']'",
            TokenKind::Comma => "','",
            TokenKind::Dot => "'.'",
            TokenKind::DotDot => "'..'",
            TokenKind::DotDotEq => "'..='",
            TokenKind::Colon => "':'",
            TokenKind::Semi => "';'",
            TokenKind::Eq => "'='",
            TokenKind::EqEq => "'=='",
            TokenKind::NotEq => "'!='",
            TokenKind::Lt => "'<'",
            TokenKind::LtEq => "'<='",
            TokenKind::Shl => "'<<'",
            TokenKind::ShlEq => "'<<='",
            TokenKind::Gt => "'>'",
            TokenKind::GtEq => "'>='",
            TokenKind::Shr => "'>>'",
            TokenKind::ShrEq => "'>>='",
            TokenKind::Plus => "'+'",
            TokenKind::PlusEq => "'+='",
            TokenKind::Minus => "'-'",
            TokenKind::MinusEq => "'-='",
            TokenKind::Star => "'*'",
            TokenKind::StarEq => "'*='",
            TokenKind::Slash => "'/'",
            TokenKind::SlashEq => "'/='",
            TokenKind::Percent => "'%'",
            TokenKind::PercentEq => "'%='",
            TokenKind::AndAnd => "'&&'",
            TokenKind::Amp => "'&'",
            TokenKind::AmpEq => "'&='",
            TokenKind::OrOr => "'||'",
            TokenKind::Pipe => "'|'",
            TokenKind::PipeEq => "'|='",
            TokenKind::Caret => "'^'",
            TokenKind::CaretEq => "'^='",
            TokenKind::Bang => "'!'",
            TokenKind::NullCoalesce => "'??'",
            TokenKind::OptChain => "'?.'",
            TokenKind::OptIndex => "'?['",
            TokenKind::Question => "'?'",
            TokenKind::FatArrow => "'=>'",
            TokenKind::Arrow => "'->'",
            TokenKind::At => "'@'",
        }
    }
}
