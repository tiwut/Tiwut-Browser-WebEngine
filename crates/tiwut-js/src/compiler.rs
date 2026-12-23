use crate::ast::*;

#[derive(Debug, Clone)]
pub enum Op {
    PushNum(f64),
    PushStr(String),
    PushRegex(String, String),
    PushBool(bool),
    PushNull,
    PushUndef,
    PushThis,
    LoadVar(String),
    StoreVar(String),
    DefVar(String, bool),
    PushScope,
    PopScope,
    MakeArray(usize),
    ArrayPush,
    ArraySpread,
    ArraySliceFrom(usize),
    MakeObject,
    ObjSet(String),
    ObjSetComputed,
    ObjSpread,
    GetProp(String, bool),
    SetProp(String),
    GetIndex(bool),
    SetIndex,
    DeleteProp(String),
    Neg,
    Pos,
    Not,
    BitNot,
    TypeOf,
    Await,
    Bin(BinOp),
    Jump(usize),
    JumpIfFalse(usize),
    JumpIfTrue(usize),
    JumpIfNullish(usize),
    Dup,
    Pop,
    Swap,
    MakeClosure(usize),
    Call(usize),
    CallMethod(String, usize, bool),
    New(usize),
    CallSpread(bool),
    CallMethodSpread(String, bool),
    Return,
    PushTry(usize),
    PopTry,
    Throw,
    ToIterKeys,
    ToIterValues,
    IterNext(usize),
}

#[derive(Debug, Clone)]
pub struct CompiledFunc {
    pub params: Vec<Param>,
    pub code: Vec<Op>,
}

#[derive(Debug, Default)]
pub struct Compiler {
    pub funcs: Vec<CompiledFunc>,
}

struct LoopCtx {
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

impl Compiler {
    pub fn compile_program(&mut self, stmts: &[Stmt]) -> Vec<Op> {
        let mut code = Vec::new();
        let mut loops = Vec::new();
        // Hoist function declarations first for standard JS semantics.
        for s in stmts {
            if let Stmt::FunctionDecl { name, params, body } = s {
                let fidx = self.compile_fn(params, body);
                code.push(Op::MakeClosure(fidx));
                code.push(Op::DefVar(name.clone(), false));
            }
        }
        for (idx, s) in stmts.iter().enumerate() {
            if matches!(s, Stmt::FunctionDecl { .. }) {
                continue;
            }
            let is_last = idx + 1 == stmts.len();
            if is_last {
                if let Stmt::Expr(e) = s {
                    self.compile_expr(e, &mut code);
                    code.push(Op::Return);
                    return code;
                }
            }
            self.compile_stmt(s, &mut code, &mut loops);
        }
        code.push(Op::PushUndef);
        code.push(Op::Return);
        code
    }

    fn compile_class_methods(&mut self, methods: &[(String, Vec<Param>, Vec<Stmt>)], code: &mut Vec<Op>) {
        let mut ctor_params = Vec::new();
        let mut ctor_body = Vec::new();
        for (m, p, b) in methods {
            if m == "constructor" {
                ctor_params = p.clone();
                ctor_body = b.clone();
            }
        }
        let ctor_idx = self.compile_fn(&ctor_params, &ctor_body);
        code.push(Op::MakeClosure(ctor_idx));
        code.push(Op::Dup);
        code.push(Op::MakeObject);
        for (m, p, b) in methods {
            if m != "constructor" {
                let midx = self.compile_fn(p, b);
                code.push(Op::MakeClosure(midx));
                code.push(Op::ObjSet(m.clone()));
            }
        }
        code.push(Op::SetProp("prototype".to_string()));
        code.push(Op::Pop);
    }

    fn compile_fn(&mut self, params: &[Param], body: &[Stmt]) -> usize {
        let mut code = Vec::new();
        for (i, p) in params.iter().enumerate() {
            let slot_name = match &p.binding {
                Binding::Ident(s) => s.clone(),
                _ => format!("__arg_{i}"),
            };
            if let Some(def) = &p.default {
                code.push(Op::LoadVar(slot_name.clone()));
                code.push(Op::PushUndef);
                code.push(Op::Bin(BinOp::StrictEq));
                let jf = emit_jump(&mut code, Op::JumpIfFalse(0));
                self.compile_expr(def, &mut code);
                code.push(Op::StoreVar(slot_name.clone()));
                code.push(Op::Pop);
                patch_jump(&mut code, jf);
            }
            if !matches!(p.binding, Binding::Ident(_)) {
                code.push(Op::LoadVar(slot_name));
                self.emit_binding_def(&p.binding, false, &mut code);
            }
        }
        let mut loops = Vec::new();
        for s in body {
            if let Stmt::FunctionDecl { name, params, body } = s {
                let fidx = self.compile_fn(params, body);
                code.push(Op::MakeClosure(fidx));
                code.push(Op::DefVar(name.clone(), false));
            }
        }
        for s in body {
            if !matches!(s, Stmt::FunctionDecl { .. }) {
                self.compile_stmt(s, &mut code, &mut loops);
            }
        }
        code.push(Op::PushUndef);
        code.push(Op::Return);
        let idx = self.funcs.len();
        self.funcs.push(CompiledFunc {
            params: params.to_vec(),
            code,
        });
        idx
    }

    fn compile_stmt(&mut self, stmt: &Stmt, code: &mut Vec<Op>, loops: &mut Vec<LoopCtx>) {
        match stmt {
            Stmt::Block(stmts) => {
                code.push(Op::PushScope);
                for s in stmts {
                    self.compile_stmt(s, code, loops);
                }
                code.push(Op::PopScope);
            }
            Stmt::VarDecl { kind, binding, init } => {
                if let Some(e) = init {
                    self.compile_expr(e, code);
                } else {
                    code.push(Op::PushUndef);
                }
                self.emit_binding_def(binding, *kind == VarKind::Const, code);
            }
            Stmt::Expr(e) => {
                self.compile_expr(e, code);
                code.push(Op::Pop);
            }
            Stmt::If { cond, then_b, else_b } => {
                self.compile_expr(cond, code);
                let jf = emit_jump(code, Op::JumpIfFalse(0));
                self.compile_stmt(then_b, code, loops);
                if let Some(eb) = else_b {
                    let jend = emit_jump(code, Op::Jump(0));
                    patch_jump(code, jf);
                    self.compile_stmt(eb, code, loops);
                    patch_jump(code, jend);
                } else {
                    patch_jump(code, jf);
                }
            }
            Stmt::While { cond, body } => {
                let start = code.len();
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                self.compile_expr(cond, code);
                let jend = emit_jump(code, Op::JumpIfFalse(0));
                self.compile_stmt(body, code, loops);
                let ctx = loops.pop().unwrap();
                for c in ctx.continues {
                    patch_jump_to(code, c, start);
                }
                code.push(Op::Jump(start));
                patch_jump(code, jend);
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
            }
            Stmt::DoWhile { body, cond } => {
                let start = code.len();
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                self.compile_stmt(body, code, loops);
                let cond_start = code.len();
                let ctx = loops.pop().unwrap();
                for c in ctx.continues {
                    patch_jump_to(code, c, cond_start);
                }
                self.compile_expr(cond, code);
                code.push(Op::JumpIfTrue(start));
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
            }
            Stmt::For { init, cond, step, body } => {
                code.push(Op::PushScope);
                if let Some(init_s) = init {
                    self.compile_stmt(init_s, code, loops);
                }
                let start = code.len();
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                let jend = if let Some(c) = cond {
                    self.compile_expr(c, code);
                    Some(emit_jump(code, Op::JumpIfFalse(0)))
                } else {
                    None
                };
                self.compile_stmt(body, code, loops);
                let step_start = code.len();
                let ctx = loops.pop().unwrap();
                for c in ctx.continues {
                    patch_jump_to(code, c, step_start);
                }
                if let Some(st) = step {
                    self.compile_expr(st, code);
                    code.push(Op::Pop);
                }
                code.push(Op::Jump(start));
                if let Some(je) = jend {
                    patch_jump(code, je);
                }
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
                code.push(Op::PopScope);
            }
            Stmt::ForOf { binding, iter, body } => {
                code.push(Op::PushScope);
                self.compile_expr(iter, code);
                code.push(Op::ToIterValues);
                let loop_start = code.len();
                let jdone = emit_jump(code, Op::IterNext(0));
                self.emit_binding_def(binding, false, code);
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                self.compile_stmt(body, code, loops);
                let ctx = loops.pop().unwrap();
                for c in ctx.continues {
                    patch_jump_to(code, c, loop_start);
                }
                code.push(Op::Jump(loop_start));
                patch_jump(code, jdone);
                code.push(Op::Pop); // pop iter state
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
                code.push(Op::PopScope);
            }
            Stmt::ForIn { name, obj, body } => {
                code.push(Op::PushScope);
                self.compile_expr(obj, code);
                code.push(Op::ToIterKeys);
                let loop_start = code.len();
                let jdone = emit_jump(code, Op::IterNext(0));
                code.push(Op::DefVar(name.clone(), false));
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                self.compile_stmt(body, code, loops);
                let ctx = loops.pop().unwrap();
                for c in ctx.continues {
                    patch_jump_to(code, c, loop_start);
                }
                code.push(Op::Jump(loop_start));
                patch_jump(code, jdone);
                code.push(Op::Pop);
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
                code.push(Op::PopScope);
            }
            Stmt::Switch { expr, cases } => {
                self.compile_expr(expr, code);
                loops.push(LoopCtx { breaks: Vec::new(), continues: Vec::new() });
                let mut next_checks = Vec::new();
                for (cond, stmts) in cases {
                    for jc in next_checks.drain(..) {
                        patch_jump(code, jc);
                    }
                    if let Some(c) = cond {
                        code.push(Op::Dup);
                        self.compile_expr(c, code);
                        code.push(Op::Bin(BinOp::StrictEq));
                        let jf = emit_jump(code, Op::JumpIfFalse(0));
                        next_checks.push(jf);
                    }
                    for s in stmts {
                        self.compile_stmt(s, code, loops);
                    }
                }
                for jc in next_checks {
                    patch_jump(code, jc);
                }
                let ctx = loops.pop().unwrap();
                for b in ctx.breaks {
                    patch_jump(code, b);
                }
                code.push(Op::Pop);
            }
            Stmt::FunctionDecl { name, params, body } => {
                let fidx = self.compile_fn(params, body);
                code.push(Op::MakeClosure(fidx));
                code.push(Op::DefVar(name.clone(), false));
            }
            Stmt::ClassDecl { name, methods } => {
                self.compile_class_methods(methods, code);
                code.push(Op::DefVar(name.clone(), false));
            }
            Stmt::Return(opt) => {
                if let Some(e) = opt {
                    self.compile_expr(e, code);
                } else {
                    code.push(Op::PushUndef);
                }
                code.push(Op::Return);
            }
            Stmt::Break => {
                let j = emit_jump(code, Op::Jump(0));
                if let Some(l) = loops.last_mut() {
                    l.breaks.push(j);
                }
            }
            Stmt::Continue => {
                let j = emit_jump(code, Op::Jump(0));
                if let Some(l) = loops.last_mut() {
                    l.continues.push(j);
                }
            }
            Stmt::Throw(e) => {
                self.compile_expr(e, code);
                code.push(Op::Throw);
            }
            Stmt::Try { try_b, catch_var, catch_b, finally_b } => {
                let jcatch = emit_jump(code, Op::PushTry(0));
                code.push(Op::PushScope);
                for s in try_b {
                    self.compile_stmt(s, code, loops);
                }
                code.push(Op::PopScope);
                code.push(Op::PopTry);
                let jend = emit_jump(code, Op::Jump(0));
                patch_jump(code, jcatch);
                code.push(Op::PushScope);
                if let Some(cv) = catch_var {
                    code.push(Op::DefVar(cv.clone(), false));
                } else {
                    code.push(Op::Pop);
                }
                for s in catch_b {
                    self.compile_stmt(s, code, loops);
                }
                code.push(Op::PopScope);
                patch_jump(code, jend);
                for s in finally_b {
                    self.compile_stmt(s, code, loops);
                }
            }
        }
    }

    fn emit_binding_def(&mut self, binding: &Binding, is_const: bool, code: &mut Vec<Op>) {
        match binding {
            Binding::Ident(n) => code.push(Op::DefVar(n.clone(), is_const)),
            Binding::Array(items) => {
                for (i, (sub, rest)) in items.iter().enumerate() {
                    code.push(Op::Dup);
                    if *rest {
                        code.push(Op::ArraySliceFrom(i));
                    } else {
                        code.push(Op::PushNum(i as f64));
                        code.push(Op::GetIndex(true));
                    }
                    self.emit_binding_def(sub, is_const, code);
                }
                code.push(Op::Pop);
            }
            Binding::Object(pairs) => {
                for (k, local, def) in pairs {
                    code.push(Op::Dup);
                    code.push(Op::GetProp(k.clone(), true));
                    if let Some(d) = def {
                        code.push(Op::Dup);
                        code.push(Op::PushUndef);
                        code.push(Op::Bin(BinOp::StrictEq));
                        let jf = emit_jump(code, Op::JumpIfFalse(0));
                        code.push(Op::Pop);
                        self.compile_expr(d, code);
                        patch_jump(code, jf);
                    }
                    code.push(Op::DefVar(local.clone(), is_const));
                }
                code.push(Op::Pop);
            }
        }
    }

    fn compile_expr(&mut self, expr: &Expr, code: &mut Vec<Op>) {
        match expr {
            Expr::Number(n) => code.push(Op::PushNum(*n)),
            Expr::String(s) => code.push(Op::PushStr(s.clone())),
            Expr::Regex(p, f) => code.push(Op::PushRegex(p.clone(), f.clone())),
            Expr::Bool(b) => code.push(Op::PushBool(*b)),
            Expr::Null => code.push(Op::PushNull),
            Expr::Undefined => code.push(Op::PushUndef),
            Expr::This => code.push(Op::PushThis),
            Expr::Ident(s) => code.push(Op::LoadVar(s.clone())),
            Expr::Template(parts) => {
                code.push(Op::PushStr(String::new()));
                for p in parts {
                    match p {
                        TemplatePart::Lit(s) => {
                            if !s.is_empty() {
                                code.push(Op::PushStr(s.clone()));
                                code.push(Op::Bin(BinOp::Add));
                            }
                        }
                        TemplatePart::Expr(e) => {
                            self.compile_expr(e, code);
                            code.push(Op::PushStr(String::new()));
                            code.push(Op::Swap);
                            code.push(Op::Bin(BinOp::Add));
                            code.push(Op::Bin(BinOp::Add));
                        }
                    }
                }
            }
            Expr::Array(items) => {
                code.push(Op::MakeArray(0));
                for it in items {
                    match it {
                        ArrayItem::Elem(e) => {
                            self.compile_expr(e, code);
                            code.push(Op::ArrayPush);
                        }
                        ArrayItem::Spread(e) => {
                            self.compile_expr(e, code);
                            code.push(Op::ArraySpread);
                        }
                    }
                }
            }
            Expr::Object(props) => {
                code.push(Op::MakeObject);
                for p in props {
                    match p {
                        ObjectProp::KV(k, v) => {
                            self.compile_expr(v, code);
                            code.push(Op::ObjSet(k.clone()));
                        }
                        ObjectProp::Computed(kexpr, vexpr) => {
                            self.compile_expr(kexpr, code);
                            self.compile_expr(vexpr, code);
                            code.push(Op::ObjSetComputed);
                        }
                        ObjectProp::Spread(e) => {
                            self.compile_expr(e, code);
                            code.push(Op::ObjSpread);
                        }
                    }
                }
            }
            Expr::Comma(a, b) => {
                self.compile_expr(a, code);
                code.push(Op::Pop);
                self.compile_expr(b, code);
            }
            Expr::Function { params, body } => {
                let fidx = self.compile_fn(params, body);
                code.push(Op::MakeClosure(fidx));
            }
            Expr::ClassExpr { methods } => {
                self.compile_class_methods(methods, code);
            }
            Expr::Unary { op, expr } => {
                match op {
                    UnaryOp::Delete => {
                        if let Expr::Member { obj, prop, .. } = &**expr {
                            self.compile_expr(obj, code);
                            code.push(Op::DeleteProp(prop.clone()));
                        } else {
                            self.compile_expr(expr, code);
                            code.push(Op::Pop);
                            code.push(Op::PushBool(true));
                        }
                    }
                    UnaryOp::Typeof => {
                        if let Expr::Ident(name) = &**expr {
                            // `typeof undeclared` returns "undefined" without throwing
                            code.push(Op::LoadVar(name.clone()));
                            code.push(Op::TypeOf);
                        } else {
                            self.compile_expr(expr, code);
                            code.push(Op::TypeOf);
                        }
                    }
                    UnaryOp::Void => {
                        self.compile_expr(expr, code);
                        code.push(Op::Pop);
                        code.push(Op::PushUndef);
                    }
                    UnaryOp::Await => {
                        self.compile_expr(expr, code);
                        code.push(Op::Await);
                    }
                    _ => {
                        self.compile_expr(expr, code);
                        code.push(match op {
                            UnaryOp::Neg => Op::Neg,
                            UnaryOp::Pos => Op::Pos,
                            UnaryOp::Not => Op::Not,
                            UnaryOp::BitNot => Op::BitNot,
                            _ => unreachable!(),
                        });
                    }
                }
            }
            Expr::Update { op, prefix, target } => {
                let bin = match op {
                    UpdateOp::Inc => BinOp::Add,
                    UpdateOp::Dec => BinOp::Sub,
                };
                match &**target {
                    Expr::Ident(name) => {
                        code.push(Op::LoadVar(name.clone()));
                        if !*prefix {
                            code.push(Op::Dup);
                        }
                        code.push(Op::PushNum(1.0));
                        code.push(Op::Bin(bin));
                        code.push(Op::StoreVar(name.clone()));
                        if !*prefix {
                            code.push(Op::Pop);
                        }
                    }
                    Expr::Member { obj, prop, .. } => {
                        self.compile_expr(obj, code);
                        code.push(Op::Dup);
                        code.push(Op::GetProp(prop.clone(), false));
                        code.push(Op::PushNum(1.0));
                        code.push(Op::Bin(bin));
                        code.push(Op::SetProp(prop.clone()));
                        if !*prefix {
                            code.push(Op::PushNum(1.0));
                            code.push(Op::Bin(if matches!(op, UpdateOp::Inc) { BinOp::Sub } else { BinOp::Add }));
                        }
                    }
                    Expr::Index { obj, idx, .. } => {
                        self.compile_expr(obj, code);
                        self.compile_expr(idx, code);
                        self.compile_expr(obj, code);
                        self.compile_expr(idx, code);
                        code.push(Op::GetIndex(false));
                        code.push(Op::PushNum(1.0));
                        code.push(Op::Bin(bin));
                        code.push(Op::SetIndex);
                        if !*prefix {
                            code.push(Op::PushNum(1.0));
                            code.push(Op::Bin(if matches!(op, UpdateOp::Inc) { BinOp::Sub } else { BinOp::Add }));
                        }
                    }
                    _ => code.push(Op::PushUndef),
                }
            }
            Expr::Binary { op, left, right } => match op {
                BinOp::And => {
                    self.compile_expr(left, code);
                    code.push(Op::Dup);
                    let jf = emit_jump(code, Op::JumpIfFalse(0));
                    code.push(Op::Pop);
                    self.compile_expr(right, code);
                    patch_jump(code, jf);
                }
                BinOp::Or => {
                    self.compile_expr(left, code);
                    code.push(Op::Dup);
                    let jt = emit_jump(code, Op::JumpIfTrue(0));
                    code.push(Op::Pop);
                    self.compile_expr(right, code);
                    patch_jump(code, jt);
                }
                BinOp::Nullish => {
                    self.compile_expr(left, code);
                    code.push(Op::Dup);
                    let jn = emit_jump(code, Op::JumpIfNullish(0));
                    let jend = emit_jump(code, Op::Jump(0));
                    patch_jump(code, jn);
                    code.push(Op::Pop);
                    self.compile_expr(right, code);
                    patch_jump(code, jend);
                }
                other => {
                    self.compile_expr(left, code);
                    self.compile_expr(right, code);
                    code.push(Op::Bin(*other));
                }
            },
            Expr::Assign { op, target, val } => {
                let compound_bin = match op {
                    AssignOp::Assign => None,
                    AssignOp::Add => Some(BinOp::Add),
                    AssignOp::Sub => Some(BinOp::Sub),
                    AssignOp::Mul => Some(BinOp::Mul),
                    AssignOp::Div => Some(BinOp::Div),
                    AssignOp::Mod => Some(BinOp::Mod),
                    AssignOp::Pow => Some(BinOp::Pow),
                    AssignOp::BitAnd => Some(BinOp::BitAnd),
                    AssignOp::BitOr => Some(BinOp::BitOr),
                    AssignOp::BitXor => Some(BinOp::BitXor),
                    AssignOp::Shl => Some(BinOp::Shl),
                    AssignOp::Shr => Some(BinOp::Shr),
                    AssignOp::UShr => Some(BinOp::UShr),
                    AssignOp::And => Some(BinOp::And),
                    AssignOp::Or => Some(BinOp::Or),
                    AssignOp::Nullish => Some(BinOp::Nullish),
                };
                match &**target {
                    Expr::Ident(name) => {
                        if let Some(b) = compound_bin {
                            code.push(Op::LoadVar(name.clone()));
                            self.compile_expr(val, code);
                            code.push(Op::Bin(b));
                        } else {
                            self.compile_expr(val, code);
                        }
                        code.push(Op::StoreVar(name.clone()));
                    }
                    Expr::Member { obj, prop, .. } => {
                        self.compile_expr(obj, code);
                        if let Some(b) = compound_bin {
                            code.push(Op::Dup);
                            code.push(Op::GetProp(prop.clone(), false));
                            self.compile_expr(val, code);
                            code.push(Op::Bin(b));
                        } else {
                            self.compile_expr(val, code);
                        }
                        code.push(Op::SetProp(prop.clone()));
                    }
                    Expr::Index { obj, idx, .. } => {
                        if let Some(b) = compound_bin {
                            self.compile_expr(obj, code);
                            self.compile_expr(idx, code);
                            self.compile_expr(obj, code);
                            self.compile_expr(idx, code);
                            code.push(Op::GetIndex(false));
                            self.compile_expr(val, code);
                            code.push(Op::Bin(b));
                            code.push(Op::SetIndex);
                            return;
                        }
                        self.compile_expr(obj, code);
                        self.compile_expr(idx, code);
                        self.compile_expr(val, code);
                        code.push(Op::SetIndex);
                    }
                    _ => code.push(Op::PushUndef),
                }
            }
            Expr::Ternary { cond, then_e, else_e } => {
                self.compile_expr(cond, code);
                let jf = emit_jump(code, Op::JumpIfFalse(0));
                self.compile_expr(then_e, code);
                let jend = emit_jump(code, Op::Jump(0));
                patch_jump(code, jf);
                self.compile_expr(else_e, code);
                patch_jump(code, jend);
            }
            Expr::Member { obj, prop, optional } => {
                self.compile_expr(obj, code);
                code.push(Op::GetProp(prop.clone(), *optional));
            }
            Expr::Index { obj, idx, optional } => {
                self.compile_expr(obj, code);
                self.compile_expr(idx, code);
                code.push(Op::GetIndex(*optional));
            }
            Expr::Call { callee, args } => {
                let has_spread = args.iter().any(|a| matches!(a, CallArg::Spread(_)));
                if let Expr::Member { obj, prop, optional } = &**callee {
                    self.compile_expr(obj, code);
                    if has_spread {
                        self.compile_args_array(args, code);
                        code.push(Op::CallMethodSpread(prop.clone(), *optional));
                    } else {
                        for a in args {
                            if let CallArg::Expr(e) = a {
                                self.compile_expr(e, code);
                            }
                        }
                        code.push(Op::CallMethod(prop.clone(), args.len(), *optional));
                    }
                } else {
                    self.compile_expr(callee, code);
                    if has_spread {
                        self.compile_args_array(args, code);
                        code.push(Op::CallSpread(false));
                    } else {
                        for a in args {
                            if let CallArg::Expr(e) = a {
                                self.compile_expr(e, code);
                            }
                        }
                        code.push(Op::Call(args.len()));
                    }
                }
            }
            Expr::New { callee, args } => {
                let has_spread = args.iter().any(|a| matches!(a, CallArg::Spread(_)));
                self.compile_expr(callee, code);
                if has_spread {
                    self.compile_args_array(args, code);
                    code.push(Op::CallSpread(true));
                } else {
                    for a in args {
                        if let CallArg::Expr(e) = a {
                            self.compile_expr(e, code);
                        }
                    }
                    code.push(Op::New(args.len()));
                }
            }
        }
    }

    fn compile_args_array(&mut self, args: &[CallArg], code: &mut Vec<Op>) {
        code.push(Op::MakeArray(0));
        for a in args {
            match a {
                CallArg::Expr(e) => {
                    self.compile_expr(e, code);
                    code.push(Op::ArrayPush);
                }
                CallArg::Spread(e) => {
                    self.compile_expr(e, code);
                    code.push(Op::ArraySpread);
                }
            }
        }
    }
}

fn emit_jump(code: &mut Vec<Op>, op: Op) -> usize {
    let idx = code.len();
    code.push(op);
    idx
}

fn patch_jump(code: &mut [Op], idx: usize) {
    let target = code.len();
    patch_jump_to(code, idx, target);
}

fn patch_jump_to(code: &mut [Op], idx: usize, target: usize) {
    match &mut code[idx] {
        Op::Jump(t)
        | Op::JumpIfFalse(t)
        | Op::JumpIfTrue(t)
        | Op::JumpIfNullish(t)
        | Op::PushTry(t)
        | Op::IterNext(t) => *t = target,
        _ => {}
    }
}
