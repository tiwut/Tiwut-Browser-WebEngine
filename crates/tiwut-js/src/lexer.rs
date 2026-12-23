#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Number(f64),
    String(String),
    Regex(String, String),
    TemplateStart(String),
    TemplateMid(String),
    TemplateEnd(String),
    TemplateFull(String),
    Ident(String),
    // Keywords
    Let,
    Const,
    Var,
    Function,
    Return,
    If,
    Else,
    While,
    Do,
    For,
    Of,
    In,
    Break,
    Continue,
    Switch,
    Case,
    Default,
    Try,
    Catch,
    Finally,
    Throw,
    New,
    Typeof,
    Instanceof,
    Delete,
    Void,
    Async,
    Await,
    Debugger,
    True,
    False,
    Null,
    Undefined,
    This,
    Class,
    // Punctuation & Operators
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Dot,
    DotDotDot,
    OptChain,
    Comma,
    Semi,
    Colon,
    Question,
    QuestionQuestion,
    Arrow,
    Plus,
    PlusPlus,
    PlusEq,
    Minus,
    MinusMinus,
    MinusEq,
    Star,
    StarStar,
    StarStarEq,
    StarEq,
    Slash,
    SlashEq,
    Percent,
    PercentEq,
    Eq,
    EqEq,
    EqEqEq,
    Bang,
    BangEq,
    BangEqEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    AndAndEq,
    OrOr,
    OrOrEq,
    QQEq,
    Amp,
    AmpEq,
    Pipe,
    PipeEq,
    Caret,
    CaretEq,
    Tilde,
    Shl,
    ShlEq,
    Shr,
    ShrEq,
    UShr,
    UShrEq,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub pos: usize,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut template_brace_stack: Vec<i32> = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // HTML comment `<!--` or `-->` in legacy scripts
        if bytes[i..].starts_with(b"<!--") || bytes[i..].starts_with(b"-->") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Regex literal when `/` cannot be division after previous token
        if b == b'/' && !tokens.last().is_some_and(|t: &Token| can_end_expr(&t.kind)) {
            if let Some((pat, flags, ni)) = read_regex(src, i) {
                tokens.push(Token { kind: TokenKind::Regex(pat, flags), pos: i });
                i = ni;
                continue;
            }
        }

        let pos = i;
        // String literal
        if b == b'"' || b == b'\'' {
            let (s, ni) = read_string(src, i, b)?;
            tokens.push(Token { kind: TokenKind::String(s), pos });
            i = ni;
            continue;
        }
        // Template literal start
        if b == b'`' {
            let (tok, ni, has_expr) = read_template_chunk(src, i + 1, true)?;
            tokens.push(Token { kind: tok, pos });
            i = ni;
            if has_expr {
                template_brace_stack.push(0);
            }
            continue;
        }
        // Closing brace continuing a template literal
        if b == b'}' && template_brace_stack.last().is_some_and(|&d| d == 0) {
            template_brace_stack.pop();
            let (tok, ni, has_expr) = read_template_chunk(src, i + 1, false)?;
            tokens.push(Token { kind: tok, pos });
            i = ni;
            if has_expr {
                template_brace_stack.push(0);
            }
            continue;
        }

        // Numbers
        if b.is_ascii_digit() || (b == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) {
            let (num, ni) = read_number(src, i)?;
            tokens.push(Token { kind: TokenKind::Number(num), pos });
            i = ni;
            continue;
        }

        // Identifiers & keywords
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let word = &src[start..i];
            let kind = match word {
                "let" => TokenKind::Let,
                "const" => TokenKind::Const,
                "var" => TokenKind::Var,
                "function" => TokenKind::Function,
                "return" => TokenKind::Return,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "while" => TokenKind::While,
                "do" => TokenKind::Do,
                "for" => TokenKind::For,
                "of" => TokenKind::Of,
                "in" => TokenKind::In,
                "break" => TokenKind::Break,
                "continue" => TokenKind::Continue,
                "switch" => TokenKind::Switch,
                "case" => TokenKind::Case,
                "default" => TokenKind::Default,
                "try" => TokenKind::Try,
                "catch" => TokenKind::Catch,
                "finally" => TokenKind::Finally,
                "throw" => TokenKind::Throw,
                "new" => TokenKind::New,
                "typeof" => TokenKind::Typeof,
                "instanceof" => TokenKind::Instanceof,
                "delete" => TokenKind::Delete,
                "void" => TokenKind::Void,
                "async" => TokenKind::Async,
                "await" => TokenKind::Await,
                "debugger" => TokenKind::Debugger,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                "null" => TokenKind::Null,
                "undefined" => TokenKind::Undefined,
                "this" => TokenKind::This,
                "class" => TokenKind::Class,
                _ => TokenKind::Ident(word.to_string()),
            };
            tokens.push(Token { kind, pos });
            continue;
        }

        // Multi-char & single-char punctuation
        let rest = &bytes[i..];
        let (kind, adv) = if rest.starts_with(b"===") {
            (TokenKind::EqEqEq, 3)
        } else if rest.starts_with(b"!==") {
            (TokenKind::BangEqEq, 3)
        } else if rest.starts_with(b">>>=") {
            (TokenKind::UShrEq, 4)
        } else if rest.starts_with(b">>>") {
            (TokenKind::UShr, 3)
        } else if rest.starts_with(b"...") {
            (TokenKind::DotDotDot, 3)
        } else if rest.starts_with(b"&&=") {
            (TokenKind::AndAndEq, 3)
        } else if rest.starts_with(b"||=") {
            (TokenKind::OrOrEq, 3)
        } else if rest.starts_with(b"\x3f\x3f=") {
            (TokenKind::QQEq, 3)
        } else if rest.starts_with(b"**=") {
            (TokenKind::StarStarEq, 3)
        } else if rest.starts_with(b"<<=") {
            (TokenKind::ShlEq, 3)
        } else if rest.starts_with(b">>=") {
            (TokenKind::ShrEq, 3)
        } else if rest.starts_with(b"==") {
            (TokenKind::EqEq, 2)
        } else if rest.starts_with(b"!=") {
            (TokenKind::BangEq, 2)
        } else if rest.starts_with(b"<=") {
            (TokenKind::LtEq, 2)
        } else if rest.starts_with(b">=") {
            (TokenKind::GtEq, 2)
        } else if rest.starts_with(b"&&") {
            (TokenKind::AndAnd, 2)
        } else if rest.starts_with(b"||") {
            (TokenKind::OrOr, 2)
        } else if rest.starts_with(b"??") {
            (TokenKind::QuestionQuestion, 2)
        } else if rest.starts_with(b"?.") && !rest.get(2).is_some_and(|c| c.is_ascii_digit()) {
            (TokenKind::OptChain, 2)
        } else if rest.starts_with(b"=>") {
            (TokenKind::Arrow, 2)
        } else if rest.starts_with(b"++") {
            (TokenKind::PlusPlus, 2)
        } else if rest.starts_with(b"--") {
            (TokenKind::MinusMinus, 2)
        } else if rest.starts_with(b"+=") {
            (TokenKind::PlusEq, 2)
        } else if rest.starts_with(b"-=") {
            (TokenKind::MinusEq, 2)
        } else if rest.starts_with(b"*=") {
            (TokenKind::StarEq, 2)
        } else if rest.starts_with(b"/=") {
            (TokenKind::SlashEq, 2)
        } else if rest.starts_with(b"%=") {
            (TokenKind::PercentEq, 2)
        } else if rest.starts_with(b"&=") {
            (TokenKind::AmpEq, 2)
        } else if rest.starts_with(b"|=") {
            (TokenKind::PipeEq, 2)
        } else if rest.starts_with(b"^=") {
            (TokenKind::CaretEq, 2)
        } else if rest.starts_with(b"**") {
            (TokenKind::StarStar, 2)
        } else if rest.starts_with(b"<<") {
            (TokenKind::Shl, 2)
        } else if rest.starts_with(b">>") {
            (TokenKind::Shr, 2)
        } else {
            let k = match b {
                b'(' => TokenKind::LParen,
                b')' => TokenKind::RParen,
                b'{' => {
                    if let Some(top) = template_brace_stack.last_mut() {
                        *top += 1;
                    }
                    TokenKind::LBrace
                }
                b'}' => {
                    if let Some(top) = template_brace_stack.last_mut() {
                        *top -= 1;
                    }
                    TokenKind::RBrace
                }
                b'[' => TokenKind::LBracket,
                b']' => TokenKind::RBracket,
                b'.' => TokenKind::Dot,
                b',' => TokenKind::Comma,
                b';' => TokenKind::Semi,
                b':' => TokenKind::Colon,
                b'?' => TokenKind::Question,
                b'+' => TokenKind::Plus,
                b'-' => TokenKind::Minus,
                b'*' => TokenKind::Star,
                b'/' => TokenKind::Slash,
                b'%' => TokenKind::Percent,
                b'=' => TokenKind::Eq,
                b'!' => TokenKind::Bang,
                b'<' => TokenKind::Lt,
                b'>' => TokenKind::Gt,
                b'&' => TokenKind::Amp,
                b'|' => TokenKind::Pipe,
                b'^' => TokenKind::Caret,
                b'~' => TokenKind::Tilde,
                _ => {
                    i += 1;
                    continue;
                }
            };
            (k, 1)
        };
        tokens.push(Token { kind, pos });
        i += adv;
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        pos: bytes.len(),
    });
    Ok(tokens)
}

fn read_string(src: &str, start: usize, quote: u8) -> Result<(String, usize), String> {
    let bytes = src.as_bytes();
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == quote {
            return Ok((out, i + 1));
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            match bytes[i] {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'\'' => out.push('\''),
                b'"' => out.push('"'),
                b'0' => out.push('\0'),
                b'\n' => {}
                b'\r' => {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        i += 1;
                    }
                }
                b'x' if i + 2 < bytes.len() => {
                    if let Ok(cp) = u32::from_str_radix(&src[i + 1..i + 3], 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                        }
                    }
                    i += 2;
                }
                b'u' if i + 1 < bytes.len() && bytes[i + 1] == b'{' => {
                    if let Some(end_rel) = src[i + 2..].find('}') {
                        if let Ok(cp) = u32::from_str_radix(&src[i + 2..i + 2 + end_rel], 16) {
                            if let Some(ch) = char::from_u32(cp) {
                                out.push(ch);
                            }
                        }
                        i += 2 + end_rel;
                    }
                }
                b'u' if i + 4 < bytes.len() => {
                    if let Ok(cp) = u32::from_str_radix(&src[i + 1..i + 5], 16) {
                        if let Some(ch) = char::from_u32(cp) {
                            out.push(ch);
                        }
                    }
                    i += 4;
                }
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Err("Unterminated string literal".to_string())
}

fn read_template_chunk(src: &str, start: usize, is_head: bool) -> Result<(TokenKind, usize, bool), String> {
    let bytes = src.as_bytes();
    let mut i = start;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'`' {
            let kind = if is_head {
                TokenKind::TemplateFull(out)
            } else {
                TokenKind::TemplateEnd(out)
            };
            return Ok((kind, i + 1, false));
        }
        if b == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            let kind = if is_head {
                TokenKind::TemplateStart(out)
            } else {
                TokenKind::TemplateMid(out)
            };
            return Ok((kind, i + 2, true));
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 1;
            match bytes[i] {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                other => out.push(other as char),
            }
            i += 1;
        } else {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Err("Unterminated template literal".to_string())
}

fn read_number(src: &str, start: usize) -> Result<(f64, usize), String> {
    let bytes = src.as_bytes();
    let mut i = start;
    if bytes[i..].starts_with(b"0x") || bytes[i..].starts_with(b"0X") {
        i += 2;
        let s = i;
        while i < bytes.len() && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
            i += 1;
        }
        let clean = src[s..i].replace('_', "");
        let v = u64::from_str_radix(&clean, 16).map_err(|_| "bad hex number")?;
        if i < bytes.len() && bytes[i] == b'n' { i += 1; }
        return Ok((v as f64, i));
    }
    if bytes[i..].starts_with(b"0b") || bytes[i..].starts_with(b"0B") {
        i += 2;
        let s = i;
        while i < bytes.len() && matches!(bytes[i], b'0' | b'1' | b'_') {
            i += 1;
        }
        let clean = src[s..i].replace('_', "");
        let v = u64::from_str_radix(&clean, 2).unwrap_or(0);
        if i < bytes.len() && bytes[i] == b'n' { i += 1; }
        return Ok((v as f64, i));
    }
    if bytes[i..].starts_with(b"0o") || bytes[i..].starts_with(b"0O") {
        i += 2;
        let s = i;
        while i < bytes.len() && (matches!(bytes[i], b'0'..=b'7' | b'_')) {
            i += 1;
        }
        let clean = src[s..i].replace('_', "");
        let v = u64::from_str_radix(&clean, 8).unwrap_or(0);
        if i < bytes.len() && bytes[i] == b'n' { i += 1; }
        return Ok((v as f64, i));
    }
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' && (i + 1 >= bytes.len() || bytes[i + 1] != b'.') {
        i += 1;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    let clean = src[start..i].replace('_', "");
    let v = clean.parse::<f64>().map_err(|_| format!("bad number: {clean}"))?;
    if i < bytes.len() && bytes[i] == b'n' {
        i += 1;
    }
    Ok((v, i))
}

fn can_end_expr(k: &TokenKind) -> bool {
    matches!(
        k,
        TokenKind::Number(_)
            | TokenKind::String(_)
            | TokenKind::Regex(_, _)
            | TokenKind::TemplateEnd(_)
            | TokenKind::TemplateFull(_)
            | TokenKind::Ident(_)
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Null
            | TokenKind::Undefined
            | TokenKind::This
            | TokenKind::RParen
            | TokenKind::RBracket
            | TokenKind::PlusPlus
            | TokenKind::MinusMinus
    )
}

fn read_regex(src: &str, start: usize) -> Option<(String, String, usize)> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'/') {
        return None;
    }
    if matches!(bytes.get(start + 1), Some(b'/' | b'*')) {
        return None;
    }
    let mut i = start + 1;
    let mut in_class = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' || b == b'\r' {
            return None;
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == b'[' {
            in_class = true;
            i += 1;
            continue;
        }
        if b == b']' {
            in_class = false;
            i += 1;
            continue;
        }
        if b == b'/' && !in_class {
            let pat = src[start + 1..i].to_string();
            i += 1;
            let fstart = i;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let flags = src[fstart..i].to_string();
            return Some((pat, flags, i));
        }
        let ch = src[i..].chars().next()?;
        i += ch.len_utf8();
    }
    None
}
