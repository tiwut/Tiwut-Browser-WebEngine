use crate::ast::*;
use crate::lexer::{Token, TokenKind};

pub fn parse_program(tokens: &[Token]) -> Result<Vec<Stmt>, String> {
    let mut p = Parser { tokens, pos: 0 };
    let mut stmts = Vec::new();
    while !p.at_eof() {
        if p.eat(&TokenKind::Semi) {
            continue;
        }
        stmts.push(p.parse_stmt()?);
    }
    Ok(stmts)
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &TokenKind {
        self.tokens.get(self.pos).map(|t| &t.kind).unwrap_or(&TokenKind::Eof)
    }

    fn peek2(&self) -> &TokenKind {
        self.tokens.get(self.pos + 1).map(|t| &t.kind).unwrap_or(&TokenKind::Eof)
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    fn next(&mut self) -> TokenKind {
        let k = self.peek().clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        k
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.peek() == kind {
            self.next();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> Result<(), String> {
        if self.eat(kind) {
            Ok(())
        } else {
            Err(format!("Expected {:?}, got {:?}", kind, self.peek()))
        }
    }

    fn expect_ident(&mut self) -> Result<String, String> {
        match self.next() {
            TokenKind::Ident(s) => Ok(s),
            other => Err(format!("Expected identifier, got {other:?}")),
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, String> {
        match self.peek() {
            TokenKind::Semi => {
                self.next();
                Ok(Stmt::Block(Vec::new()))
            }
            TokenKind::LBrace => self.parse_block().map(Stmt::Block),
            TokenKind::Let => {
                self.next();
                self.parse_var_decl(VarKind::Let)
            }
            TokenKind::Const => {
                self.next();
                self.parse_var_decl(VarKind::Const)
            }
            TokenKind::Var => {
                self.next();
                self.parse_var_decl(VarKind::Var)
            }
            TokenKind::Async if self.peek2() == &TokenKind::Function => {
                self.next();
                self.parse_function_decl()
            }
            TokenKind::Function => self.parse_function_decl(),
            TokenKind::Class => self.parse_class_decl(),
            TokenKind::Debugger => {
                self.next();
                self.eat(&TokenKind::Semi);
                Ok(Stmt::Block(Vec::new()))
            }
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::Do => self.parse_do_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Switch => self.parse_switch(),
            TokenKind::Try => self.parse_try(),
            TokenKind::Return => {
                self.next();
                if self.eat(&TokenKind::Semi) || matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                    Ok(Stmt::Return(None))
                } else {
                    let e = self.parse_comma_expr()?;
                    self.eat(&TokenKind::Semi);
                    Ok(Stmt::Return(Some(e)))
                }
            }
            TokenKind::Break => {
                self.next();
                if matches!(self.peek(), TokenKind::Ident(_)) {
                    self.next();
                }
                self.eat(&TokenKind::Semi);
                Ok(Stmt::Break)
            }
            TokenKind::Continue => {
                self.next();
                if matches!(self.peek(), TokenKind::Ident(_)) {
                    self.next();
                }
                self.eat(&TokenKind::Semi);
                Ok(Stmt::Continue)
            }
            TokenKind::Throw => {
                self.next();
                let e = self.parse_comma_expr()?;
                self.eat(&TokenKind::Semi);
                Ok(Stmt::Throw(e))
            }
            TokenKind::Ident(_) if self.peek2() == &TokenKind::Colon => {
                self.next();
                self.next();
                self.parse_stmt()
            }
            _ => {
                let e = self.parse_comma_expr()?;
                self.eat(&TokenKind::Semi);
                Ok(Stmt::Expr(e))
            }
        }
    }

    fn parse_block(&mut self) -> Result<Vec<Stmt>, String> {
        self.expect(&TokenKind::LBrace)?;
        let mut stmts = Vec::new();
        while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            stmts.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(stmts)
    }

    fn parse_binding(&mut self) -> Result<Binding, String> {
        match self.peek().clone() {
            TokenKind::Ident(s) => {
                self.next();
                Ok(Binding::Ident(s))
            }
            TokenKind::LBracket => {
                self.next();
                let mut items = Vec::new();
                while !matches!(self.peek(), TokenKind::RBracket | TokenKind::Eof) {
                    if self.eat(&TokenKind::Comma) {
                        items.push((Binding::Ident("_".into()), false));
                        continue;
                    }
                    let rest = self.eat(&TokenKind::DotDotDot);
                    let sub = self.parse_binding()?;
                    if self.eat(&TokenKind::Eq) {
                        let _ = self.parse_expr(0)?;
                    }
                    items.push((sub, rest));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket)?;
                Ok(Binding::Array(items))
            }
            TokenKind::LBrace => {
                self.next();
                let mut pairs = Vec::new();
                while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                    if self.eat(&TokenKind::DotDotDot) {
                        let local = self.expect_ident()?;
                        pairs.push((local.clone(), local, None));
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                        continue;
                    }
                    let key = self.expect_ident_or_kw()?;
                    let local = if self.eat(&TokenKind::Colon) {
                        self.expect_ident()?
                    } else {
                        key.clone()
                    };
                    let def = if self.eat(&TokenKind::Eq) {
                        Some(self.parse_expr(0)?)
                    } else {
                        None
                    };
                    pairs.push((key, local, def));
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace)?;
                Ok(Binding::Object(pairs))
            }
            other => Err(format!("Invalid binding: {other:?}")),
        }
    }

    fn parse_var_decl(&mut self, kind: VarKind) -> Result<Stmt, String> {
        let mut decls = Vec::new();
        loop {
            let binding = self.parse_binding()?;
            let init = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            decls.push(Stmt::VarDecl { kind, binding, init });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.eat(&TokenKind::Semi);
        if decls.len() == 1 {
            Ok(decls.pop().unwrap())
        } else {
            Ok(Stmt::Block(decls))
        }
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, String> {
        self.expect(&TokenKind::LParen)?;
        let mut params = Vec::new();
        while !matches!(self.peek(), TokenKind::RParen | TokenKind::Eof) {
            let rest = self.eat(&TokenKind::DotDotDot);
            let binding = self.parse_binding()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            params.push(Param { binding, default, rest });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        Ok(params)
    }

    fn parse_comma_expr(&mut self) -> Result<Expr, String> {
        let mut e = self.parse_expr(0)?;
        while self.eat(&TokenKind::Comma) {
            let rhs = self.parse_expr(0)?;
            e = Expr::Comma(Box::new(e), Box::new(rhs));
        }
        Ok(e)
    }

    fn parse_function_decl(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::Function)?;
        let name = self.expect_ident()?;
        let params = self.parse_params()?;
        let body = self.parse_block()?;
        Ok(Stmt::FunctionDecl { name, params, body })
    }

    fn parse_class_decl(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::Class)?;
        let name = self.expect_ident()?;
        if self.peek() == &TokenKind::Ident("extends".to_string()) {
            self.next();
            let _ = self.parse_expr(17)?;
        }
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            if matches!(self.peek(), TokenKind::Ident(s) if s == "static" || s == "get" || s == "set")
                || self.peek() == &TokenKind::Async
            {
                if self.peek2() != &TokenKind::LParen {
                    self.next();
                }
            }
            let mname = self.expect_ident_or_kw()?;
            if self.peek() == &TokenKind::Eq {
                self.next();
                let _ = self.parse_expr(0)?;
                self.eat(&TokenKind::Semi);
                continue;
            }
            let params = self.parse_params()?;
            let body = self.parse_block()?;
            methods.push((mname, params, body));
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(Stmt::ClassDecl { name, methods })
    }

    fn parse_if(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::If)?;
        self.expect(&TokenKind::LParen)?;
        let cond = self.parse_comma_expr()?;
        self.expect(&TokenKind::RParen)?;
        let then_b = Box::new(self.parse_stmt()?);
        let else_b = if self.eat(&TokenKind::Else) {
            Some(Box::new(self.parse_stmt()?))
        } else {
            None
        };
        Ok(Stmt::If { cond, then_b, else_b })
    }

    fn parse_while(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::While)?;
        self.expect(&TokenKind::LParen)?;
        let cond = self.parse_comma_expr()?;
        self.expect(&TokenKind::RParen)?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::While { cond, body })
    }

    fn parse_do_while(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::Do)?;
        let body = Box::new(self.parse_stmt()?);
        self.expect(&TokenKind::While)?;
        self.expect(&TokenKind::LParen)?;
        let cond = self.parse_comma_expr()?;
        self.expect(&TokenKind::RParen)?;
        self.eat(&TokenKind::Semi);
        Ok(Stmt::DoWhile { body, cond })
    }

    fn parse_for(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::For)?;
        let _ = self.eat(&TokenKind::Await);
        self.expect(&TokenKind::LParen)?;
        if self.eat(&TokenKind::Semi) {
            let cond = if self.peek() == &TokenKind::Semi { None } else { Some(self.parse_comma_expr()?) };
            self.expect(&TokenKind::Semi)?;
            let step = if self.peek() == &TokenKind::RParen { None } else { Some(self.parse_comma_expr()?) };
            self.expect(&TokenKind::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            return Ok(Stmt::For { init: None, cond, step, body });
        }

        let is_decl = matches!(self.peek(), TokenKind::Let | TokenKind::Const | TokenKind::Var);
        if is_decl {
            let kind = match self.next() {
                TokenKind::Let => VarKind::Let,
                TokenKind::Const => VarKind::Const,
                _ => VarKind::Var,
            };
            let binding = self.parse_binding()?;
            if self.eat(&TokenKind::Of) {
                let iter = self.parse_comma_expr()?;
                self.expect(&TokenKind::RParen)?;
                let body = Box::new(self.parse_stmt()?);
                return Ok(Stmt::ForOf { binding, iter, body });
            }
            if self.eat(&TokenKind::In) {
                let obj = self.parse_comma_expr()?;
                self.expect(&TokenKind::RParen)?;
                let body = Box::new(self.parse_stmt()?);
                let name = match binding {
                    Binding::Ident(s) => s,
                    _ => String::from("_"),
                };
                return Ok(Stmt::ForIn { name, obj, body });
            }
            let init_expr = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            let mut extra_decls = vec![Stmt::VarDecl { kind, binding, init: init_expr }];
            while self.eat(&TokenKind::Comma) {
                let b2 = self.parse_binding()?;
                let i2 = if self.eat(&TokenKind::Eq) { Some(self.parse_expr(0)?) } else { None };
                extra_decls.push(Stmt::VarDecl { kind, binding: b2, init: i2 });
            }
            self.expect(&TokenKind::Semi)?;
            let cond = if self.peek() == &TokenKind::Semi { None } else { Some(self.parse_comma_expr()?) };
            self.expect(&TokenKind::Semi)?;
            let step = if self.peek() == &TokenKind::RParen { None } else { Some(self.parse_comma_expr()?) };
            self.expect(&TokenKind::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            let init_stmt = if extra_decls.len() == 1 {
                extra_decls.pop().unwrap()
            } else {
                Stmt::Block(extra_decls)
            };
            return Ok(Stmt::For {
                init: Some(Box::new(init_stmt)),
                cond,
                step,
                body,
            });
        }

        let init_e = self.parse_comma_expr()?;
        if self.peek() == &TokenKind::RParen {
            if let Expr::Binary { op: BinOp::In, left, right } = init_e {
                self.expect(&TokenKind::RParen)?;
                let body = Box::new(self.parse_stmt()?);
                let name = match *left {
                    Expr::Ident(s) => s,
                    _ => "_".into(),
                };
                return Ok(Stmt::ForIn { name, obj: *right, body });
            }
        }
        if self.eat(&TokenKind::Of) {
            let iter = self.parse_comma_expr()?;
            self.expect(&TokenKind::RParen)?;
            let body = Box::new(self.parse_stmt()?);
            let binding = match init_e {
                Expr::Ident(s) => Binding::Ident(s),
                _ => Binding::Ident("_".into()),
            };
            return Ok(Stmt::ForOf { binding, iter, body });
        }
        self.expect(&TokenKind::Semi)?;
        let cond = if self.peek() == &TokenKind::Semi { None } else { Some(self.parse_comma_expr()?) };
        self.expect(&TokenKind::Semi)?;
        let step = if self.peek() == &TokenKind::RParen { None } else { Some(self.parse_comma_expr()?) };
        self.expect(&TokenKind::RParen)?;
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::For {
            init: Some(Box::new(Stmt::Expr(init_e))),
            cond,
            step,
            body,
        })
    }

    fn parse_switch(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::Switch)?;
        self.expect(&TokenKind::LParen)?;
        let expr = self.parse_comma_expr()?;
        self.expect(&TokenKind::RParen)?;
        self.expect(&TokenKind::LBrace)?;
        let mut cases = Vec::new();
        while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
            let cond = if self.eat(&TokenKind::Case) {
                let c = self.parse_expr(0)?;
                self.expect(&TokenKind::Colon)?;
                Some(c)
            } else if self.eat(&TokenKind::Default) {
                self.expect(&TokenKind::Colon)?;
                None
            } else {
                break;
            };
            let mut stmts = Vec::new();
            while !matches!(
                self.peek(),
                TokenKind::Case | TokenKind::Default | TokenKind::RBrace | TokenKind::Eof
            ) {
                stmts.push(self.parse_stmt()?);
            }
            cases.push((cond, stmts));
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(Stmt::Switch { expr, cases })
    }

    fn parse_try(&mut self) -> Result<Stmt, String> {
        self.expect(&TokenKind::Try)?;
        let try_b = self.parse_block()?;
        let (catch_var, catch_b) = if self.eat(&TokenKind::Catch) {
            let var = if self.eat(&TokenKind::LParen) {
                let id = self.expect_ident()?;
                self.expect(&TokenKind::RParen)?;
                Some(id)
            } else {
                None
            };
            (var, self.parse_block()?)
        } else {
            (None, Vec::new())
        };
        let finally_b = if self.eat(&TokenKind::Finally) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        Ok(Stmt::Try {
            try_b,
            catch_var,
            catch_b,
            finally_b,
        })
    }

    fn parse_expr(&mut self, min_bp: u8) -> Result<Expr, String> {
        let mut lhs = self.parse_prefix()?;
        loop {
            // Postfix call / member / index / update
            match self.peek() {
                TokenKind::Dot => {
                    self.next();
                    let prop = self.expect_ident_or_kw()?;
                    lhs = Expr::Member {
                        obj: Box::new(lhs),
                        prop,
                        optional: false,
                    };
                    continue;
                }
                TokenKind::OptChain => {
                    self.next();
                    if self.eat(&TokenKind::LBracket) {
                        let idx = self.parse_expr(0)?;
                        self.expect(&TokenKind::RBracket)?;
                        lhs = Expr::Index {
                            obj: Box::new(lhs),
                            idx: Box::new(idx),
                            optional: true,
                        };
                    } else {
                        let prop = self.expect_ident_or_kw()?;
                        lhs = Expr::Member {
                            obj: Box::new(lhs),
                            prop,
                            optional: true,
                        };
                    }
                    continue;
                }
                TokenKind::LBracket => {
                    self.next();
                    let idx = self.parse_expr(0)?;
                    self.expect(&TokenKind::RBracket)?;
                    lhs = Expr::Index {
                        obj: Box::new(lhs),
                        idx: Box::new(idx),
                        optional: false,
                    };
                    continue;
                }
                TokenKind::LParen => {
                    let args = self.parse_call_args()?;
                    lhs = Expr::Call {
                        callee: Box::new(lhs),
                        args,
                    };
                    continue;
                }
                TokenKind::PlusPlus if min_bp <= 20 => {
                    self.next();
                    lhs = Expr::Update {
                        op: UpdateOp::Inc,
                        prefix: false,
                        target: Box::new(lhs),
                    };
                    continue;
                }
                TokenKind::MinusMinus if min_bp <= 20 => {
                    self.next();
                    lhs = Expr::Update {
                        op: UpdateOp::Dec,
                        prefix: false,
                        target: Box::new(lhs),
                    };
                    continue;
                }
                _ => {}
            }

            // Assignment & Ternary & Binary operators
            if let Some(assign_op) = self.peek_assign_op() {
                if 2 < min_bp {
                    break;
                }
                self.next();
                let val = self.parse_expr(2)?;
                lhs = Expr::Assign {
                    op: assign_op,
                    target: Box::new(lhs),
                    val: Box::new(val),
                };
                continue;
            }

            if self.peek() == &TokenKind::Question && 3 >= min_bp {
                self.next();
                let then_e = self.parse_expr(0)?;
                self.expect(&TokenKind::Colon)?;
                let else_e = self.parse_expr(3)?;
                lhs = Expr::Ternary {
                    cond: Box::new(lhs),
                    then_e: Box::new(then_e),
                    else_e: Box::new(else_e),
                };
                continue;
            }

            let Some((l_bp, r_bp, bin_op)) = self.peek_bin_op() else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            self.next();
            let rhs = self.parse_expr(r_bp)?;
            lhs = Expr::Binary {
                op: bin_op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> Result<Expr, String> {
        match self.peek().clone() {
            TokenKind::Number(n) => {
                self.next();
                Ok(Expr::Number(n))
            }
            TokenKind::String(s) => {
                self.next();
                Ok(Expr::String(s))
            }
            TokenKind::Regex(pat, flags) => {
                self.next();
                Ok(Expr::Regex(pat, flags))
            }
            TokenKind::TemplateFull(s) => {
                self.next();
                Ok(Expr::Template(vec![TemplatePart::Lit(s)]))
            }
            TokenKind::TemplateStart(s) => {
                self.next();
                let mut parts = vec![TemplatePart::Lit(s)];
                loop {
                    let e = self.parse_expr(0)?;
                    parts.push(TemplatePart::Expr(e));
                    match self.next() {
                        TokenKind::TemplateMid(m) => parts.push(TemplatePart::Lit(m)),
                        TokenKind::TemplateEnd(end) => {
                            parts.push(TemplatePart::Lit(end));
                            break;
                        }
                        other => return Err(format!("Bad template token: {other:?}")),
                    }
                }
                Ok(Expr::Template(parts))
            }
            TokenKind::True => {
                self.next();
                Ok(Expr::Bool(true))
            }
            TokenKind::False => {
                self.next();
                Ok(Expr::Bool(false))
            }
            TokenKind::Null => {
                self.next();
                Ok(Expr::Null)
            }
            TokenKind::Undefined => {
                self.next();
                Ok(Expr::Undefined)
            }
            TokenKind::This => {
                self.next();
                Ok(Expr::This)
            }
            TokenKind::Ident(s) => {
                self.next();
                if self.eat(&TokenKind::Arrow) {
                    let body = self.parse_arrow_body()?;
                    return Ok(Expr::Function {
                        params: vec![Param { binding: Binding::Ident(s), default: None, rest: false }],
                        body,
                    });
                }
                Ok(Expr::Ident(s))
            }
            TokenKind::Async => {
                self.next();
                match self.peek() {
                    TokenKind::Function => {
                        self.next();
                        if matches!(self.peek(), TokenKind::Ident(_)) {
                            self.next();
                        }
                        let params = self.parse_params()?;
                        let body = self.parse_block()?;
                        Ok(Expr::Function { params, body })
                    }
                    TokenKind::LParen if self.looks_like_arrow_params() => {
                        let params = self.parse_params()?;
                        self.expect(&TokenKind::Arrow)?;
                        let body = self.parse_arrow_body()?;
                        Ok(Expr::Function { params, body })
                    }
                    TokenKind::Ident(_) if self.peek2() == &TokenKind::Arrow => {
                        let s = self.expect_ident()?;
                        self.expect(&TokenKind::Arrow)?;
                        let body = self.parse_arrow_body()?;
                        Ok(Expr::Function {
                            params: vec![Param { binding: Binding::Ident(s), default: None, rest: false }],
                            body,
                        })
                    }
                    _ => Ok(Expr::Ident("async".into())),
                }
            }
            TokenKind::Class => {
                self.next();
                if matches!(self.peek(), TokenKind::Ident(_)) {
                    self.next();
                }
                if self.peek() == &TokenKind::Ident("extends".to_string()) {
                    self.next();
                    let _ = self.parse_expr(17)?;
                }
                self.expect(&TokenKind::LBrace)?;
                let mut methods = Vec::new();
                while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                    if self.eat(&TokenKind::Semi) {
                        continue;
                    }
                    if matches!(self.peek(), TokenKind::Ident(s) if s == "static" || s == "get" || s == "set")
                        || self.peek() == &TokenKind::Async
                    {
                        if self.peek2() != &TokenKind::LParen {
                            self.next();
                        }
                    }
                    let mname = self.expect_ident_or_kw()?;
                    if self.peek() == &TokenKind::Eq {
                        self.next();
                        let _ = self.parse_expr(0)?;
                        self.eat(&TokenKind::Semi);
                        continue;
                    }
                    let params = self.parse_params()?;
                    let body = self.parse_block()?;
                    methods.push((mname, params, body));
                }
                self.expect(&TokenKind::RBrace)?;
                Ok(Expr::ClassExpr { methods })
            }
            TokenKind::Function => {
                self.next();
                if matches!(self.peek(), TokenKind::Ident(_)) {
                    self.next();
                }
                let params = self.parse_params()?;
                let body = self.parse_block()?;
                Ok(Expr::Function { params, body })
            }
            TokenKind::LParen => {
                if self.looks_like_arrow_params() {
                    let params = self.parse_params()?;
                    self.expect(&TokenKind::Arrow)?;
                    let body = self.parse_arrow_body()?;
                    return Ok(Expr::Function { params, body });
                }
                self.next();
                let e = self.parse_comma_expr()?;
                self.expect(&TokenKind::RParen)?;
                Ok(e)
            }
            TokenKind::LBracket => {
                self.next();
                let mut items = Vec::new();
                while !matches!(self.peek(), TokenKind::RBracket | TokenKind::Eof) {
                    if self.eat(&TokenKind::Comma) {
                        items.push(ArrayItem::Elem(Expr::Undefined));
                        continue;
                    }
                    if self.eat(&TokenKind::DotDotDot) {
                        items.push(ArrayItem::Spread(self.parse_expr(0)?));
                    } else {
                        items.push(ArrayItem::Elem(self.parse_expr(0)?));
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBracket)?;
                Ok(Expr::Array(items))
            }
            TokenKind::LBrace => {
                self.next();
                let mut props = Vec::new();
                while !matches!(self.peek(), TokenKind::RBrace | TokenKind::Eof) {
                    if self.eat(&TokenKind::DotDotDot) {
                        props.push(ObjectProp::Spread(self.parse_expr(0)?));
                    } else if self.eat(&TokenKind::LBracket) {
                        let kexpr = self.parse_expr(0)?;
                        self.expect(&TokenKind::RBracket)?;
                        if self.peek() == &TokenKind::LParen {
                            let params = self.parse_params()?;
                            let body = self.parse_block()?;
                            props.push(ObjectProp::Computed(kexpr, Expr::Function { params, body }));
                        } else {
                            self.expect(&TokenKind::Colon)?;
                            let v = self.parse_expr(0)?;
                            props.push(ObjectProp::Computed(kexpr, v));
                        }
                    } else {
                        if matches!(self.peek(), TokenKind::Ident(s) if s == "get" || s == "set")
                            && matches!(self.peek2(), TokenKind::Ident(_) | TokenKind::String(_))
                        {
                            self.next();
                        }
                        let key = self.expect_prop_key()?;
                        if self.eat(&TokenKind::Colon) {
                            let v = self.parse_expr(0)?;
                            props.push(ObjectProp::KV(key, v));
                        } else if self.peek() == &TokenKind::LParen {
                            let params = self.parse_params()?;
                            let body = self.parse_block()?;
                            props.push(ObjectProp::KV(key, Expr::Function { params, body }));
                        } else {
                            props.push(ObjectProp::KV(key.clone(), Expr::Ident(key)));
                        }
                    }
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RBrace)?;
                Ok(Expr::Object(props))
            }
            TokenKind::New => {
                self.next();
                let callee = self.parse_new_target()?;
                let args = if self.peek() == &TokenKind::LParen {
                    self.parse_call_args()?
                } else {
                    Vec::new()
                };
                Ok(Expr::New {
                    callee: Box::new(callee),
                    args,
                })
            }
            TokenKind::Minus => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Neg, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Plus => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Pos, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Bang => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Not, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Tilde => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::BitNot, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Typeof => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Typeof, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Delete => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Delete, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Void => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Void, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::Await => {
                self.next();
                Ok(Expr::Unary { op: UnaryOp::Await, expr: Box::new(self.parse_expr(17)?) })
            }
            TokenKind::PlusPlus => {
                self.next();
                Ok(Expr::Update { op: UpdateOp::Inc, prefix: true, target: Box::new(self.parse_expr(18)?) })
            }
            TokenKind::MinusMinus => {
                self.next();
                Ok(Expr::Update { op: UpdateOp::Dec, prefix: true, target: Box::new(self.parse_expr(18)?) })
            }
            other => {
                let bpos = self.tokens.get(self.pos).map(|t| t.pos).unwrap_or(0);
                Err(format!("Unexpected token in expression: {other:?} @{bpos}"))
            }
        }
    }

    fn parse_new_target(&mut self) -> Result<Expr, String> {
        let mut lhs = if self.peek() == &TokenKind::LParen {
            self.next();
            let e = self.parse_comma_expr()?;
            self.expect(&TokenKind::RParen)?;
            e
        } else {
            Expr::Ident(self.expect_ident_or_kw()?)
        };
        loop {
            if self.eat(&TokenKind::Dot) {
                let prop = self.expect_ident_or_kw()?;
                lhs = Expr::Member {
                    obj: Box::new(lhs),
                    prop,
                    optional: false,
                };
            } else if self.eat(&TokenKind::LBracket) {
                let idx = self.parse_comma_expr()?;
                self.expect(&TokenKind::RBracket)?;
                lhs = Expr::Index {
                    obj: Box::new(lhs),
                    idx: Box::new(idx),
                    optional: false,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn looks_like_arrow_params(&self) -> bool {
        let mut i = self.pos;
        if self.tokens.get(i).map(|t| &t.kind) != Some(&TokenKind::LParen) {
            return false;
        }
        let mut depth = 0i32;
        while i < self.tokens.len() {
            match &self.tokens[i].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return self.tokens.get(i + 1).map(|t| &t.kind) == Some(&TokenKind::Arrow);
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn parse_arrow_body(&mut self) -> Result<Vec<Stmt>, String> {
        if self.peek() == &TokenKind::LBrace {
            self.parse_block()
        } else {
            let e = self.parse_expr(2)?;
            Ok(vec![Stmt::Return(Some(e))])
        }
    }

    fn parse_call_args(&mut self) -> Result<Vec<CallArg>, String> {
        self.expect(&TokenKind::LParen)?;
        let mut args = Vec::new();
        while !matches!(self.peek(), TokenKind::RParen | TokenKind::Eof) {
            if self.eat(&TokenKind::DotDotDot) {
                args.push(CallArg::Spread(self.parse_expr(0)?));
            } else {
                args.push(CallArg::Expr(self.parse_expr(0)?));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen)?;
        Ok(args)
    }

    fn expect_prop_key(&mut self) -> Result<String, String> {
        match self.peek().clone() {
            TokenKind::String(s) => {
                self.next();
                Ok(s)
            }
            TokenKind::Number(n) => {
                self.next();
                Ok(if n.fract() == 0.0 { format!("{}", n as i64) } else { n.to_string() })
            }
            _ => self.expect_ident_or_kw(),
        }
    }

    fn expect_ident_or_kw(&mut self) -> Result<String, String> {
        match self.next() {
            TokenKind::Ident(s) => Ok(s),
            TokenKind::Delete => Ok("delete".into()),
            TokenKind::Default => Ok("default".into()),
            TokenKind::In => Ok("in".into()),
            TokenKind::Of => Ok("of".into()),
            TokenKind::If => Ok("if".into()),
            TokenKind::Else => Ok("else".into()),
            TokenKind::For => Ok("for".into()),
            TokenKind::While => Ok("while".into()),
            TokenKind::Do => Ok("do".into()),
            TokenKind::Switch => Ok("switch".into()),
            TokenKind::Case => Ok("case".into()),
            TokenKind::Break => Ok("break".into()),
            TokenKind::Continue => Ok("continue".into()),
            TokenKind::Try => Ok("try".into()),
            TokenKind::Catch => Ok("catch".into()),
            TokenKind::Finally => Ok("finally".into()),
            TokenKind::Throw => Ok("throw".into()),
            TokenKind::Return => Ok("return".into()),
            TokenKind::Function => Ok("function".into()),
            TokenKind::Var => Ok("var".into()),
            TokenKind::Let => Ok("let".into()),
            TokenKind::Const => Ok("const".into()),
            TokenKind::Class => Ok("class".into()),
            TokenKind::New => Ok("new".into()),
            TokenKind::This => Ok("this".into()),
            TokenKind::Void => Ok("void".into()),
            TokenKind::Typeof => Ok("typeof".into()),
            TokenKind::Instanceof => Ok("instanceof".into()),
            TokenKind::Async => Ok("async".into()),
            TokenKind::Await => Ok("await".into()),
            TokenKind::Debugger => Ok("debugger".into()),
            TokenKind::True => Ok("true".into()),
            TokenKind::False => Ok("false".into()),
            TokenKind::Null => Ok("null".into()),
            TokenKind::Undefined => Ok("undefined".into()),
            other => Err(format!("Expected property name, got {other:?}")),
        }
    }

    fn peek_assign_op(&self) -> Option<AssignOp> {
        match self.peek() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Mod),
            TokenKind::StarStarEq => Some(AssignOp::Pow),
            TokenKind::AmpEq => Some(AssignOp::BitAnd),
            TokenKind::PipeEq => Some(AssignOp::BitOr),
            TokenKind::CaretEq => Some(AssignOp::BitXor),
            TokenKind::ShlEq => Some(AssignOp::Shl),
            TokenKind::ShrEq => Some(AssignOp::Shr),
            TokenKind::UShrEq => Some(AssignOp::UShr),
            TokenKind::AndAndEq => Some(AssignOp::And),
            TokenKind::OrOrEq => Some(AssignOp::Or),
            TokenKind::QQEq => Some(AssignOp::Nullish),
            _ => None,
        }
    }

    fn peek_bin_op(&self) -> Option<(u8, u8, BinOp)> {
        let _ = self.peek2();
        Some(match self.peek() {
            TokenKind::QuestionQuestion => (4, 5, BinOp::Nullish),
            TokenKind::OrOr => (5, 6, BinOp::Or),
            TokenKind::AndAnd => (6, 7, BinOp::And),
            TokenKind::Pipe => (7, 8, BinOp::BitOr),
            TokenKind::Caret => (8, 9, BinOp::BitXor),
            TokenKind::Amp => (9, 10, BinOp::BitAnd),
            TokenKind::EqEq => (10, 11, BinOp::Eq),
            TokenKind::EqEqEq => (10, 11, BinOp::StrictEq),
            TokenKind::BangEq => (10, 11, BinOp::Ne),
            TokenKind::BangEqEq => (10, 11, BinOp::StrictNe),
            TokenKind::Lt => (11, 12, BinOp::Lt),
            TokenKind::LtEq => (11, 12, BinOp::Le),
            TokenKind::Gt => (11, 12, BinOp::Gt),
            TokenKind::GtEq => (11, 12, BinOp::Ge),
            TokenKind::In => (11, 12, BinOp::In),
            TokenKind::Instanceof => (11, 12, BinOp::Instanceof),
            TokenKind::Shl => (12, 13, BinOp::Shl),
            TokenKind::Shr => (12, 13, BinOp::Shr),
            TokenKind::UShr => (12, 13, BinOp::UShr),
            TokenKind::Plus => (13, 14, BinOp::Add),
            TokenKind::Minus => (13, 14, BinOp::Sub),
            TokenKind::Star => (14, 15, BinOp::Mul),
            TokenKind::Slash => (14, 15, BinOp::Div),
            TokenKind::Percent => (14, 15, BinOp::Mod),
            TokenKind::StarStar => (16, 15, BinOp::Pow),
            _ => return None,
        })
    }
}
